use crate::{
    classfile::class::ConstantPoolInfo as Cp,
    classloader::class_loader,
    common::{
        error::{ClassChangeType, Exception, JvmError, Throwable},
        stack_frame::{init_stack_frame, StackFrame},
        value::StackFrameValue,
    },
    native::native::run_native,
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::{debug::dprint, u8c::u8s_to_u16},
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Virtual,
    Interface,
    Special,
    Static,
}

fn method_ref(
    frame: &StackFrame,
    metaspace: &Metaspace,
    kind: Kind,
) -> Result<(String, String, String), Throwable> {
    let class = &metaspace.classes[frame.class];
    let invalid = || {
        JvmError::class_format(
            &class.class_name,
            "Invalid method reference",
            Some(frame.pc as u32),
        )
    };
    let pool = &class.constant_pool;
    let index = u8s_to_u16(&frame.code[frame.pc + 1..frame.pc + 3]) as usize;
    let (owner, signature) = match pool.get(index) {
        Some(Cp::Methodref(owner, signature)) if kind != Kind::Interface => (owner, signature),
        // Java 8 的静态接口方法和 Interface.super.method() 也使用 InterfaceMethodref。
        Some(Cp::InterfaceMethodref(owner, signature)) if kind != Kind::Virtual => {
            (owner, signature)
        }
        _ => return Err(invalid().into()),
    };
    let owner = class.class_name_at(*owner).ok_or_else(invalid)?;
    let Some(Cp::NameAndType(name, desc)) = pool.get(*signature as usize) else {
        return Err(invalid().into());
    };
    let (Some(Cp::Utf8(name)), Some(Cp::Utf8(desc))) =
        (pool.get(*name as usize), pool.get(*desc as usize))
    else {
        return Err(invalid().into());
    };
    Ok((owner.clone(), name.clone(), desc.clone()))
}

fn invoke(
    kind: Kind,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last().unwrap();
    let (owner, name, descriptor) = method_ref(frame, metaspace, kind)?;
    let is_static = kind == Kind::Static;
    let lookup = if is_static {
        owner
    } else {
        // invokeinterface 的 count 按槽计数，Tomato 操作数栈中 long/double 各占一个值。
        let depth = get_parameter_count(&descriptor) + 1;
        let receiver = frame
            .op_stack
            .len()
            .checked_sub(depth)
            .and_then(|i| frame.op_stack.get(i));
        let id = match receiver {
            Some(StackFrameValue::Reference(id)) => *id,
            Some(StackFrameValue::Null) => {
                return Err(Exception::null_pointer("Null receiver").into())
            }
            _ => {
                return Err(JvmError::class_format(
                    &frame.class_name,
                    "Invalid receiver",
                    Some(frame.pc as u32),
                )
                .into())
            }
        };
        if kind == Kind::Special {
            owner
        } else if heap.is_array(id as usize) {
            "java/lang/Object".to_owned()
        } else {
            let id = heap.get_object_class_id(id as usize)?;
            metaspace.classes[id as usize].class_name.clone()
        }
    };

    if is_static || kind == Kind::Special {
        class_loader::find_class(&lookup, stack, heap, metaspace)?;
    }
    // 构造方法不继承。普通方法按名称和完整描述符沿父类查找。
    let method = if name == "<init>" {
        metaspace.get_method_from_pool(&lookup, &name, &descriptor)
    } else {
        metaspace
            .get_method_from_root(&lookup, &name, &descriptor)
            .0
    };
    let method = method.ok_or_else(|| JvmError::NoSuchMethodError {
        class_name: lookup.clone(),
        method_name: name.clone(),
        method_descriptor: Some(descriptor.clone()),
        message: "Method not found".into(),
    })?;
    if (method.access_flag & 0x0008 != 0) != is_static {
        return Err(JvmError::IncompatibleClassChangeError {
            class_name: lookup,
            change_type: ClassChangeType::StaticNonStaticChanged,
            message: name,
        }
        .into());
    }
    if method.access_flag & 0x0400 != 0 {
        return Err(JvmError::AbstractMethodError {
            class_name: lookup,
            method_name: name,
            message: descriptor,
        }
        .into());
    }

    let frame = stack.last_mut().unwrap();
    frame.pc += if kind == Kind::Interface { 5 } else { 3 };
    if is_static && method.class_name == "tomato/test/StringHelper" && name == "print20240503" {
        let value = frame.op_stack.pop().unwrap();
        return dprint(value, stack, heap, metaspace);
    }
    if method.access_flag & 0x0100 != 0 {
        return run_native(&method.clone(), stack, heap, metaspace);
    }
    let mut callee = init_stack_frame(frame, method, usize::from(!is_static));
    if !is_static {
        callee.local[0] = frame.op_stack.pop().unwrap();
    }
    stack.push(callee);
    Ok(())
}

pub fn invokevirtual(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    invoke(Kind::Virtual, stack, heap, metaspace)
}

pub fn invokeinterface(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    invoke(Kind::Interface, stack, heap, metaspace)
}

pub fn invokespecial(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    invoke(Kind::Special, stack, heap, metaspace)
}

pub fn invokestatic(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    invoke(Kind::Static, stack, heap, metaspace)
}

pub fn get_parameter_count(descriptor: &str) -> usize {
    let mut count = 0;
    let mut chars = descriptor.chars();

    if chars.next() != Some('(') {
        return 0;
    }

    let mut in_object = false;
    for c in chars {
        if c == ')' {
            break;
        }

        if in_object {
            if c == ';' {
                in_object = false;
                count += 1;
            }
            continue;
        }

        if c == '[' {
            continue;
        }

        if c == 'L' {
            in_object = true;
            continue;
        }

        match c {
            'B' | 'C' | 'D' | 'F' | 'I' | 'J' | 'S' | 'Z' => count += 1,
            _ => {}
        }
    }

    count
}
