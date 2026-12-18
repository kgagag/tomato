use std::collections::HashSet;

use crate::{
    classloader::class_loader::read_class_file,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

// 对尚未加载的父接口只读取 class 文件，不能因为类型检查执行 <clinit>。
fn subtype(
    actual: &str,
    target: &str,
    space: &Metaspace,
    seen: &mut HashSet<String>,
) -> Result<bool, Throwable> {
    if actual == target || target == "java/lang/Object" {
        return Ok(true);
    }
    if actual == "java/lang/Object" || !seen.insert(actual.to_owned()) {
        return Ok(false);
    }
    let parsed;
    let class = if let Some(&id) = space.class_map.get(actual) {
        &space.classes[id]
    } else {
        parsed = read_class_file(&actual.to_owned())?;
        &parsed
    };
    for &index in class
        .interfaces
        .iter()
        .chain(std::iter::once(&class.super_class))
    {
        if let Some(name) = class.class_name_at(index) {
            if subtype(name, target, space, seen)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(crate) fn primitive(name: &str) -> bool {
    matches!(
        name,
        "boolean" | "char" | "float" | "double" | "byte" | "short" | "int" | "long" | "void"
    )
}

// 引用类型数组的直接元素是 Lname; 或另一个数组。基本类型只允许完全相同。
fn component(array: &str) -> Option<&str> {
    let rest = array.strip_prefix('[')?;
    if rest.starts_with('[') {
        Some(rest)
    } else {
        rest.strip_prefix('L')?.strip_suffix(';')
    }
}

pub(crate) fn assignable(actual: &str, target: &str, space: &Metaspace) -> Result<bool, Throwable> {
    if actual == target {
        return Ok(true);
    }
    if primitive(actual) || primitive(target) {
        return Ok(false);
    }
    if target.starts_with('[') {
        return match (component(actual), component(target)) {
            (Some(a), Some(t)) => assignable(a, t, space),
            _ => Ok(false),
        };
    }
    if actual.starts_with('[') {
        return Ok(matches!(
            target,
            "java/lang/Object" | "java/lang/Cloneable" | "java/io/Serializable"
        ));
    }
    subtype(actual, target, space, &mut HashSet::new())
}

pub(crate) fn reference_name(id: u32, heap: &Heap, space: &Metaspace) -> Result<String, Throwable> {
    if !heap.is_array(id as usize) {
        return Ok(
            space.classes[heap.get_object_class_id(id as usize)? as usize]
                .class_name
                .clone(),
        );
    }
    let (cid, atype, rank) = heap.get_array_info(id);
    let mut name = "[".repeat(rank as usize);
    if let Some(cid) = cid {
        let base = heap
            .unresolved_components
            .get(&id)
            .unwrap_or_else(|| &space.classes[cid as usize].class_name);
        name.push('L');
        name.push_str(base);
        name.push(';');
    } else {
        let letter = b"ZCFDBSIJ"
            .get((atype as usize).wrapping_sub(4))
            .ok_or_else(|| JvmError::class_format("array", "Invalid primitive array type", None))?;
        name.push(*letter as char);
    }
    Ok(name)
}

// 常见的精确类型和父类匹配不需要构造数组描述符或遍历接口。
pub(crate) fn matches_reference(
    id: u32,
    target: &str,
    heap: &Heap,
    space: &Metaspace,
) -> Result<bool, Throwable> {
    if target == "java/lang/Object" {
        return Ok(true);
    }
    if heap.is_array(id as usize) {
        return assignable(&reference_name(id, heap, space)?, target, space);
    }
    let actual = &space.classes[heap.get_object_class_id(id as usize)? as usize].class_name;
    if actual == target || space.is_subclass(actual, target) {
        return Ok(true);
    }
    assignable(actual, target, space)
}

pub(super) fn matches_descriptor(
    id: u32,
    descriptor: &str,
    heap: &Heap,
    space: &Metaspace,
) -> Result<bool, Throwable> {
    let target = match descriptor
        .strip_prefix('L')
        .and_then(|s| s.strip_suffix(';'))
    {
        Some(name) => name,
        None if descriptor.starts_with('[') => descriptor,
        None => return Ok(false),
    };
    matches_reference(id, target, heap, space)
}

pub(crate) fn check_store(
    array: u32,
    value: u32,
    heap: &Heap,
    space: &Metaspace,
) -> Result<(), Throwable> {
    let array_name = reference_name(array, heap, space)?;
    let actual = reference_name(value, heap, space)?;
    if let Some(target) = component(&array_name) {
        if assignable(&actual, target, space)? {
            return Ok(());
        }
    }
    Err(Exception::ArrayStoreException(actual.replace('/', ".")).into())
}

pub(super) fn target_name<'a>(
    frame: &StackFrame,
    space: &'a Metaspace,
) -> Result<&'a str, Throwable> {
    let Some(&[_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated type instruction"));
    };
    space.classes[frame.class]
        .class_name_at(u16::from_be_bytes([hi, lo]))
        .map(String::as_str)
        .ok_or_else(|| frame.verify_error("Invalid type reference"))
}

pub fn instanceof(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let target = target_name(frame, metaspace)?;
    let result = match frame.op_stack.pop() {
        Some(StackFrameValue::Null) => false,
        Some(StackFrameValue::Reference(id)) => {
            assignable(&reference_name(id, heap, metaspace)?, target, metaspace)?
        }
        _ => {
            return Err(JvmError::class_format(
                &frame.class_name,
                "instanceof requires a reference",
                Some(frame.pc as u32),
            )
            .into())
        }
    };
    frame.op_stack.push(StackFrameValue::Int(i32::from(result)));
    frame.pc += 3;
    Ok(())
}
