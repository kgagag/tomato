use super::opcode_instanceof::{matches_descriptor, matches_reference};
use std::collections::{HashMap, HashSet};

use crate::{
    classfile::class::{ConstantPoolInfo as Cp, InitState, MethodAccessFlag},
    classloader::class_loader,
    common::{
        error::{ClassChangeType, Exception, JvmError, Throwable},
        stack_frame::{push_stack_frame, StackFrame},
        value::StackFrameValue,
    },
    native::native::run_native,
    runtime::{heap::Heap, metaspace::Metaspace},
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
) -> Result<(String, String, String, bool), Throwable> {
    let class = &metaspace.classes[frame.class];
    let invalid = || {
        JvmError::class_format(
            &class.class_name,
            "Invalid method reference",
            Some(frame.pc as u32),
        )
    };
    let pool = &class.constant_pool;
    let Some(&[_, hi, lo, ref tail @ ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated invocation"));
    };
    if kind == Kind::Interface && !matches!(tail, [1..=255, 0, ..]) {
        return Err(frame.verify_error("Invalid invokeinterface operands"));
    }
    let index = u16::from_be_bytes([hi, lo]) as usize;
    let (owner, signature, interface) = match pool.get(index) {
        Some(Cp::Methodref(owner, signature)) if kind != Kind::Interface => {
            (owner, signature, false)
        }
        // Java 8 的静态接口方法和 Interface.super.method() 也使用 InterfaceMethodref。
        Some(Cp::InterfaceMethodref(owner, signature)) if kind != Kind::Virtual => {
            (owner, signature, true)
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
    if name == "<clinit>" || (name == "<init>" && (kind != Kind::Special || interface)) {
        return Err(frame.verify_error("Invalid initializer invocation"));
    }
    Ok((owner.clone(), name.clone(), desc.clone(), interface))
}

// 只有类及其父类都没有实现时才搜索接口。子接口的声明会遮蔽父接口的声明。
fn default_owner(
    receiver: &str,
    name: &str,
    descriptor: &str,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<Option<String>, Throwable> {
    let mut pending = Vec::new();
    let mut class = &metaspace.classes[metaspace.class_map[receiver]];
    loop {
        pending.extend(class.interface_names());
        if class.super_class_name.is_empty() {
            break;
        }
        class = &metaspace.classes[class.super_class_id];
    }

    let mut parents = HashMap::new();
    let mut defaults = Vec::new();
    let mut shadowed = Vec::new();
    while let Some(owner) = pending.pop() {
        if parents.contains_key(&owner) {
            continue;
        }
        let interface = class_loader::find_class(&owner, stack, heap, metaspace)?;
        let supers = interface.interface_names();
        let pool = &interface.constant_pool;
        if let Some(method) = interface.method_info.iter().find(|m| {
            !MethodAccessFlag::Private.is_set(m.access_flag)
                && !MethodAccessFlag::Static.is_set(m.access_flag)
                && matches!(&pool[m.name_index as usize], Cp::Utf8(n) if n == name)
                && matches!(&pool[m.descriptor_index as usize], Cp::Utf8(d) if d == descriptor)
        }) {
            shadowed.extend(supers.iter().cloned());
            if !MethodAccessFlag::Abstract.is_set(method.access_flag) {
                defaults.push(owner.clone());
            }
        }
        pending.extend(supers.iter().cloned());
        parents.insert(owner, supers);
    }

    let mut hidden = HashSet::new();
    while let Some(owner) = shadowed.pop() {
        if hidden.insert(owner.clone()) {
            shadowed.extend(parents[&owner].iter().cloned());
        }
    }
    defaults.retain(|owner| !hidden.contains(owner));
    if defaults.len() > 1 {
        return Err(JvmError::IncompatibleClassChangeError {
            class_name: receiver.to_owned(),
            change_type: ClassChangeType::InterfaceChanged,
            message: format!("Conflicting defaults for {name}{descriptor}"),
        }
        .into());
    }
    Ok(defaults.pop())
}

// 先解析接口声明，再去实际接收者上选择实现。实现类的同名方法不能代替接口声明。
fn resolve_interface_method(
    owner: &String,
    name: &str,
    descriptor: &str,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let mut pending = vec![owner.clone()];
    let mut visited = HashSet::new();
    while let Some(current) = pending.pop() {
        let class = class_loader::find_class(&current, stack, heap, space)?;
        if !visited.insert(class.id) {
            continue;
        }
        if let Some(method) = class
            .method_info
            .iter()
            .find(|m| m.method_name == name && m.descriptor == descriptor)
        {
            if !MethodAccessFlag::Static.is_set(method.access_flag) {
                return Ok(());
            }
            if &current == owner {
                return Err(JvmError::IncompatibleClassChangeError {
                    class_name: owner.clone(),
                    change_type: ClassChangeType::StaticNonStaticChanged,
                    message: name.into(),
                }
                .into());
            }
        }
        pending.extend(class.interface_names());
    }
    // 接口也能调用 Object 声明的 public 实例方法。
    let object = class_loader::find_class(&"java/lang/Object".into(), stack, heap, space)?;
    if object.method_info.iter().any(|m| {
        m.method_name == name
            && m.descriptor == descriptor
            && MethodAccessFlag::Public.is_set(m.access_flag)
            && !MethodAccessFlag::Static.is_set(m.access_flag)
    }) {
        return Ok(());
    }
    Err(JvmError::NoSuchMethodError {
        class_name: owner.clone(),
        method_name: name.into(),
        method_descriptor: Some(descriptor.into()),
        message: "Interface method not found".into(),
    }
    .into())
}

fn invoke(
    kind: Kind,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last().unwrap();
    let (owner, name, descriptor, interface) = method_ref(frame, metaspace, kind)?;
    let is_static = kind == Kind::Static;
    let (count, slots) = parameter_layout(&descriptor)
        .ok_or_else(|| frame.verify_error("Invalid invocation descriptor"))?;
    // count 是操作数栈中的值数，invokeinterface 的计数还包含 this 和宽参数的第二槽。
    if kind == Kind::Interface && usize::from(frame.code[frame.pc + 3]) != slots + 1 {
        return Err(frame.verify_error("Incorrect invokeinterface argument count"));
    }
    let start = frame
        .op_stack
        .len()
        .checked_sub(count)
        .ok_or_else(|| frame.verify_error("Missing invocation arguments"))?;
    check_reference_arguments(
        frame,
        &descriptor,
        &frame.op_stack[start..],
        heap,
        metaspace,
    )?;
    let receiver = if is_static {
        None
    } else {
        match frame.op_stack[..start].last() {
            Some(StackFrameValue::Reference(id)) => Some(*id),
            Some(StackFrameValue::Null) => {
                return Err(Exception::null_pointer("Null receiver").into())
            }
            _ => return Err(frame.verify_error("Invalid receiver")),
        }
    };
    if owner.starts_with('[') && kind != Kind::Virtual {
        return Err(frame.verify_error("Invalid array method invocation"));
    }
    if !owner.starts_with('[') {
        let class = class_loader::find_class(&owner, stack, heap, metaspace)?;
        if class.is_interface() != interface {
            return Err(JvmError::IncompatibleClassChangeError {
                class_name: owner,
                change_type: ClassChangeType::InterfaceChanged,
                message: "Method reference does not match declaring type".into(),
            }
            .into());
        }
    }
    if kind == Kind::Interface {
        resolve_interface_method(&owner, &name, &descriptor, stack, heap, metaspace)?;
    }
    let lookup = if let Some(id) = receiver {
        if !matches_reference(id, &owner, heap, metaspace)? {
            if kind == Kind::Interface {
                return Err(JvmError::IncompatibleClassChangeError {
                    class_name: owner,
                    change_type: ClassChangeType::InterfaceChanged,
                    message: "Receiver does not implement interface".into(),
                }
                .into());
            }
            return Err(stack
                .last()
                .unwrap()
                .verify_error("Wrong method receiver class"));
        }
        if kind == Kind::Special {
            owner
        } else if heap.is_array(id as usize) {
            "java/lang/Object".to_owned()
        } else {
            let id = heap.get_object_class_id(id as usize)?;
            metaspace.classes[id as usize].class_name.clone()
        }
    } else {
        owner
    };
    // 构造方法不继承。普通方法按名称和完整描述符沿父类查找。
    let method = if name == "<init>" {
        metaspace.get_method_from_pool(&lookup, &name, &descriptor)
    } else if let (Some(method), declaring) =
        metaspace.get_method_from_root(&lookup, &name, &descriptor)
    {
        // Child.read() 可能继承自 Parent，只初始化声明 read 的类。
        if is_static
            && MethodAccessFlag::Static.is_set(method.access_flag)
            && declaring.init_state != InitState::Initialized
        {
            let owner = declaring.class_name.clone();
            class_loader::init_class(&owner, stack, heap, metaspace)?;
            metaspace.get_method_from_pool(&owner, &name, &descriptor)
        } else {
            Some(method)
        }
    } else if !is_static {
        if let Some(owner) = default_owner(&lookup, &name, &descriptor, stack, heap, metaspace)? {
            metaspace.get_method_from_pool(&owner, &name, &descriptor)
        } else {
            None
        }
    } else {
        None
    };
    if kind == Kind::Interface && method.is_none() {
        return Err(JvmError::AbstractMethodError {
            class_name: lookup,
            method_name: name,
            message: descriptor,
        }
        .into());
    }
    let method = method.ok_or_else(|| JvmError::NoSuchMethodError {
        class_name: lookup.clone(),
        method_name: name.clone(),
        method_descriptor: Some(descriptor.clone()),
        message: "Method not found".into(),
    })?;
    if MethodAccessFlag::Static.is_set(method.access_flag) != is_static {
        return Err(JvmError::IncompatibleClassChangeError {
            class_name: lookup,
            change_type: ClassChangeType::StaticNonStaticChanged,
            message: name,
        }
        .into());
    }
    if kind == Kind::Interface && !MethodAccessFlag::Public.is_set(method.access_flag) {
        return Err(JvmError::IllegalAccessError {
            class_name: lookup,
            member_name: name,
            member_type: "method".into(),
            message: "Interface implementation must be public".into(),
        }
        .into());
    }
    if MethodAccessFlag::Abstract.is_set(method.access_flag) {
        return Err(JvmError::AbstractMethodError {
            class_name: lookup,
            method_name: name,
            message: descriptor,
        }
        .into());
    }

    let frame = stack.last_mut().unwrap();
    frame.pc += if kind == Kind::Interface { 5 } else { 3 };
    if MethodAccessFlag::Native.is_set(method.access_flag) {
        return run_native(&method.clone(), stack, heap, metaspace);
    }
    push_stack_frame(stack, method)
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

// 返回一个完整类型的描述符和余下的字符串，不为每次调用分配参数列表。
fn next_type(input: &str) -> Option<(&str, &str)> {
    let base = input.trim_start_matches('[');
    let width = match base.as_bytes().first()? {
        b'L' => base.find(';').filter(|&i| i > 1)? + 1,
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' => 1,
        _ => return None,
    };
    Some(input.split_at(input.len() - base.len() + width))
}

fn parameter_layout(descriptor: &str) -> Option<(usize, usize)> {
    let mut rest = descriptor.strip_prefix('(')?;
    let (mut count, mut slots) = (0, 0);
    while !rest.starts_with(')') {
        let (ty, next) = next_type(rest)?;
        rest = next;
        count += 1;
        slots += if matches!(ty, "J" | "D") { 2 } else { 1 };
    }
    let result = &rest[1..];
    if result != "V" && !next_type(result)?.1.is_empty() {
        return None;
    }
    Some((count, slots))
}

pub fn get_parameter_count(descriptor: &str) -> usize {
    parameter_layout(descriptor).map_or(0, |(count, _)| count)
}

fn check_reference_arguments(
    frame: &StackFrame,
    descriptor: &str,
    args: &[StackFrameValue],
    heap: &Heap,
    space: &Metaspace,
) -> Result<(), Throwable> {
    let mut rest = &descriptor[1..];
    for arg in args {
        let (ty, next) = next_type(rest).ok_or_else(|| frame.verify_error("Invalid parameter"))?;
        rest = next;
        if let StackFrameValue::Reference(id) = arg {
            if !matches_descriptor(*id, ty, heap, space)? {
                return Err(frame.verify_error("Wrong reference argument type"));
            }
        }
    }
    Ok(())
}
