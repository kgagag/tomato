use crate::{
    classloader::class_loader::{find_class, init_class},
    common::{
        error::{Exception, JvmError, Throwable},
        param::DataType,
        stack_frame::{init_stack_frame, StackFrame},
        value::StackFrameValue::{self, Null, Reference},
    },
    interpreter::instructions::opcode_field::{read_value, write_value},
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

fn invalid() -> Exception {
    Exception::IllegalArgumentException("Invalid reflective argument".into())
}

fn reference(value: StackFrameValue) -> Result<u32, Throwable> {
    match value {
        Reference(id) => Ok(id),
        _ => Err(invalid().into()),
    }
}

fn class_name(mirror: u32, heap: &Heap, space: &Metaspace) -> Result<String, Throwable> {
    let class = &space.classes[space.class_map["java/lang/Class"]];
    let name = heap
        .get_field_ptr(mirror, class.field_info["name"].offset)
        .ok_or_else(invalid)?;
    Ok(String::from_utf16_lossy(&java::string_units(name, heap, space)?).replace('.', "/"))
}

// slot 是声明类中原始字段表或方法表的序号，不能按接收者的同名字段查找。
fn member(id: u32, heap: &Heap, space: &Metaspace) -> Result<(String, usize), Throwable> {
    let fields = &space.classes[heap.get_object_class_id(id as usize)? as usize].field_info;
    let owner = heap
        .get_field_ptr(id, fields["clazz"].offset)
        .ok_or_else(invalid)?;
    let slot = heap.get_field_i32(id, fields["slot"].offset);
    Ok((class_name(owner, heap, space)?, slot as usize))
}

fn wrapper(ty: &DataType) -> Option<&'static str> {
    Some(match ty {
        DataType::Int => "java/lang/Integer",
        DataType::Long => "java/lang/Long",
        DataType::Float => "java/lang/Float",
        DataType::Double => "java/lang/Double",
        DataType::Byte => "java/lang/Byte",
        DataType::Char => "java/lang/Character",
        DataType::Short => "java/lang/Short",
        DataType::Boolean => "java/lang/Boolean",
        _ => return None,
    })
}

fn unbox_value(
    value: StackFrameValue,
    ty: &DataType,
    heap: &Heap,
    space: &Metaspace,
) -> Result<StackFrameValue, Throwable> {
    let Some(name) = wrapper(ty) else {
        return Ok(value);
    };
    let id = reference(value)?;
    let class = &space.classes[heap.get_object_class_id(id as usize)? as usize];
    if class.class_name != name {
        return Err(invalid().into());
    }
    Ok(read_value(heap, id, class.field_info["value"].offset, ty))
}

pub fn field(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    write: bool,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let value = write.then(|| frame.op_stack.pop().unwrap());
    let receiver = frame.op_stack.pop().unwrap();
    let (name, slot) = member(reference(frame.op_stack.pop().unwrap())?, heap, space)?;
    let class = find_class(&name, stack, heap, space)?;
    let f = class
        .field_info
        .values()
        .nth(slot)
        .ok_or_else(invalid)?
        .clone();
    let is_static = f.access_flag & 8 != 0;
    if is_static {
        init_class(&name, stack, heap, space)?;
    }
    if let Some(value) = value {
        let value = unbox_value(value, &f.data_type, heap, space)?;
        if is_static {
            return space.put_field_value_to_root(&name, &f.field_name, value);
        }
        return write_value(heap, reference(receiver)?, f.offset, &f.data_type, value);
    }
    let result = if is_static {
        space.get_field_value_from_root(&name, &f.field_name)?
    } else {
        read_value(heap, reference(receiver)?, f.offset, &f.data_type)
    };
    if let Some(wrapper) = wrapper(&f.data_type) {
        let wrapper = wrapper.to_owned();
        init_class(&wrapper, stack, heap, space)?;
        // 使用 JDK 的 valueOf，保留 Integer 和 Boolean 等包装类缓存。
        let descriptor = format!("({})L{};", f.descriptor, wrapper);
        let method = space
            .get_method_from_pool(&wrapper, &"valueOf".into(), &descriptor)
            .ok_or_else(invalid)?;
        let frame = stack.last_mut().unwrap();
        frame.op_stack.push(result);
        let next = init_stack_frame(frame, method, 0);
        stack.push(next);
    } else {
        stack.last_mut().unwrap().op_stack.push(result);
    }
    Ok(())
}

pub fn allocate(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let mirror = reference(stack.last_mut().unwrap().op_stack.pop().unwrap())?;
    let name = class_name(mirror, heap, space)?;
    let class = init_class(&name, stack, heap, space)?;
    let id = heap.create_object(class)?;
    stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(Reference(id as u32));
    Ok(())
}

pub fn call(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let args = reference(frame.op_stack.pop().unwrap())?;
    let receiver = frame.op_stack.pop().unwrap();
    let (name, slot) = member(reference(frame.op_stack.pop().unwrap())?, heap, space)?;
    let class = find_class(&name, stack, heap, space)?;
    let mut method = class.method_info.get(slot).ok_or_else(invalid)?.clone();
    let is_static = method.access_flag & 8 != 0;
    if is_static {
        init_class(&name, stack, heap, space)?;
    }
    if !is_static && method.access_flag & 2 == 0 && method.method_name != "<init>" {
        let id = reference(receiver)?;
        if !heap.is_array(id as usize) {
            let actual = space.classes[heap.get_object_class_id(id as usize)? as usize]
                .class_name
                .clone();
            if let (Some(overridden), _) =
                space.get_method_from_root(&actual, &method.method_name, &method.descriptor)
            {
                method = overridden.clone();
            }
        }
    }
    if method.access_flag & 0x0400 != 0 {
        return Err(JvmError::AbstractMethodError {
            class_name: name,
            method_name: method.method_name,
            message: "Abstract method".into(),
        }
        .into());
    }
    if method.param.len() != heap.get_array_length(args) as usize {
        return Err(invalid().into());
    }
    let frame = stack.last_mut().unwrap();
    if !is_static {
        frame.op_stack.push(receiver);
    }
    for (i, ty) in method.param.iter().enumerate() {
        let arg = heap
            .get_reference_array_element(args, i)
            .map_or(Null, |id| Reference(id as u32));
        frame.op_stack.push(unbox_value(arg, ty, heap, space)?);
    }
    if method.access_flag & 0x0100 != 0 {
        return super::native::run_native(&method, stack, heap, space);
    }
    let mut callee = init_stack_frame(frame, &method, usize::from(!is_static));
    if !is_static {
        callee.local[0] = frame.op_stack.pop().unwrap();
    }
    stack.push(callee);
    Ok(())
}
