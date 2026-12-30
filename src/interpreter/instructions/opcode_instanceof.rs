use std::{borrow::Cow, collections::HashSet, sync::Arc};

use crate::{
    classloader::{class_loader::read_class_file, loader::Loader},
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{
        heap::{Heap, UNRESOLVED_COMPONENT},
        metaspace::Metaspace,
    },
};

// 多个类可以实现同一接口。只读一次继承关系，不注册类或执行 <clinit>。
fn unloaded_parents(name: &str, space: &Metaspace) -> Result<Arc<[String]>, Throwable> {
    if let Some(parents) = space.unloaded_parents.borrow().get(name) {
        return Ok(Arc::clone(parents));
    }
    let name = name.to_owned();
    let class = read_class_file(&name)?;
    let mut parents = class.interface_names();
    if let Some(parent) = class.class_name_at(class.super_class) {
        parents.push(parent.clone());
    }
    let parents: Arc<[String]> = parents.into();
    space
        .unloaded_parents
        .borrow_mut()
        .insert(name, Arc::clone(&parents));
    Ok(parents)
}

fn subtype<'a>(
    actual: &str,
    target: &str,
    space: &'a Metaspace,
    seen: &mut HashSet<Cow<'a, str>>,
) -> Result<bool, Throwable> {
    if actual == target || target == "java/lang/Object" {
        return Ok(true);
    }
    if actual == "java/lang/Object" || seen.contains(actual) {
        return Ok(false);
    }
    let loaded = space.class_map.read().unwrap().get(actual).copied();
    let Some(id) = loaded else {
        seen.insert(Cow::Owned(actual.to_owned()));
        for name in unloaded_parents(actual, space)?.iter() {
            if subtype(name, target, space, seen)? {
                return Ok(true);
            }
        }
        return Ok(false);
    };
    let class = &space.classes[id];
    seen.insert(Cow::Borrowed(&class.class_name));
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
        return Ok(array_supertype(target));
    }
    if target == "java/lang/Object" {
        return Ok(true);
    }
    let loaded = space.class_map.read().unwrap().get(actual).copied();
    let Some(id) = loaded else {
        return subtype(actual, target, space, &mut HashSet::new());
    };
    assignable_from_class(id, target, space)
}

fn assignable_from_class(id: usize, target: &str, space: &Metaspace) -> Result<bool, Throwable> {
    // 其他线程的 defineClass 可能覆盖之前从 JAR 只读解析的继承关系。
    let version = space.definitions.load(std::sync::atomic::Ordering::Acquire);
    if version != space.type_version.get() {
        space.type_checks.borrow_mut().clear();
        space.type_version.set(version);
    }
    if let Some(&answer) = space
        .type_checks
        .borrow()
        .get(id)
        .and_then(|m| m.get(target))
    {
        return Ok(answer);
    }
    // 读接口失败时直接传播异常，不能把它记成不匹配。
    let answer = subtype(
        &space.classes[id].class_name,
        target,
        space,
        &mut HashSet::new(),
    )?;
    let mut cache = space.type_checks.borrow_mut();
    if cache.len() <= id {
        cache.resize_with(space.classes.len(), Default::default);
    }
    let checks = &mut cache[id];
    // 限制反射枚举大量类型时每个类占用的空间。
    if checks.len() >= 32 {
        checks.clear();
    }
    checks.insert(target.to_owned(), answer);
    Ok(answer)
}

// 从对象头取定义加载器。数组头保存的是最内层元素的 class_id。
pub(crate) fn reference_loader(id: u32, heap: &Heap, space: &Metaspace) -> Loader {
    if let Some(class) = heap.instance_class(id) {
        return space.classes[class as usize].loader;
    }
    let (class, atype, _) = heap.get_array_info(id);
    if atype != 12 {
        return Loader::Bootstrap;
    }
    class
        .filter(|&c| c != UNRESOLVED_COMPONENT)
        .map_or(Loader::Application, |c| space.classes[c as usize].loader)
}

// 引用的名字在各自的加载器中解析。沿父类和接口向上时使用声明方的加载器。
pub(crate) fn assignable_in(
    actual: &str,
    from: Loader,
    target: &str,
    to: Loader,
    space: &Metaspace,
) -> Result<bool, Throwable> {
    if from.namespace() == 0 && to.namespace() == 0 {
        return assignable(actual, target, space);
    }
    if target.starts_with('[') {
        return match (component(actual), component(target)) {
            (Some(a), Some(t)) => assignable_in(a, from, t, to, space),
            _ => Ok(actual == target),
        };
    }
    if actual.starts_with('[') {
        return Ok(array_supertype(target));
    }
    if primitive(actual) || primitive(target) {
        return Ok(actual == target);
    }
    if target == "java/lang/Object" {
        return Ok(true);
    }
    let expected = space.loaded(to, target);
    if let Some(id) = expected {
        if space.classes[id].loader.namespace() == 0 && from.namespace() == 0 {
            return assignable(actual, target, space);
        }
    }
    let Some(id) = space.loaded(from, actual) else {
        return if from.namespace() == 0 && expected.is_none() {
            assignable(actual, target, space)
        } else {
            Ok(false)
        };
    };
    let mut pending = vec![id];
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let class = &space.classes[id];
        if Some(id) == expected {
            return Ok(true);
        }
        if class.loader.namespace() == 0 {
            if expected.is_none_or(|id| space.classes[id].loader.namespace() == 0)
                && assignable_from_class(id, target, space)?
            {
                return Ok(true);
            }
            continue;
        }
        if !class.super_class_name.is_empty() {
            pending.push(class.super_class_id);
        }
        for &index in &class.interfaces {
            if let Some(id) = class
                .class_name_at(index)
                .and_then(|n| space.loaded(class.loader, n))
            {
                pending.push(id);
            }
        }
    }
    Ok(false)
}

pub(crate) fn matches_in(
    id: u32,
    target: &str,
    loader: Loader,
    heap: &Heap,
    space: &Metaspace,
) -> Result<bool, Throwable> {
    if target == "java/lang/Object" {
        return Ok(true);
    }
    if loader.namespace() == 0 {
        return matches_reference(id, target, heap, space);
    }
    let from = reference_loader(id, heap, space);
    assignable_in(
        &reference_name(id, heap, space)?,
        from,
        target,
        loader,
        space,
    )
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
        let base = array_base(id, cid, heap, space)?;
        name.push('L');
        name.push_str(&base);
        name.push(';');
    } else {
        let letter = b"ZCFDBSIJ"
            .get((atype as usize).wrapping_sub(4))
            .ok_or_else(|| JvmError::class_format("array", "Invalid primitive array type", None))?;
        name.push(*letter as char);
    }
    Ok(name)
}

fn array_supertype(name: &str) -> bool {
    matches!(
        name,
        "java/lang/Object" | "java/lang/Cloneable" | "java/io/Serializable"
    )
}

// 数组可能比元素类先创建，这时数组头里的类 ID 只是占位符。
fn array_base<'a>(
    id: u32,
    cid: u32,
    heap: &Heap,
    space: &'a Metaspace,
) -> Result<Cow<'a, str>, Throwable> {
    if cid == UNRESOLVED_COMPONENT {
        return heap.unresolved_component(id).map(Cow::Owned);
    }
    Ok(Cow::Borrowed(&space.classes[cid as usize].class_name))
}

// 直接比较数组头中的维数和元素类型，不为每次类型检查拼接数组描述符。
pub(crate) fn matches_array(
    id: u32,
    (rank, atype, base): (u8, u8, Option<&str>),
    heap: &Heap,
    space: &Metaspace,
) -> Result<bool, Throwable> {
    let (cid, actual_type, actual_rank) = heap.get_array_info(id);
    if actual_rank != rank {
        // int[][] 可以赋给 Object[]，因为它的每个元素都是 int[]。
        return Ok(actual_rank > rank && base.is_some_and(array_supertype));
    }
    match (cid, base) {
        (Some(cid), Some(name)) => assignable_in(
            &array_base(id, cid, heap, space)?,
            reference_loader(id, heap, space),
            name,
            Loader::Application,
            space,
        ),
        (None, None) => Ok(actual_type == atype),
        _ => Ok(false),
    }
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
    let Some(class_id) = heap.instance_class(id) else {
        return match super::opcode_array::array_type(target) {
            Some(array) => matches_array(id, array, heap, space),
            None => Ok(array_supertype(target)),
        };
    };
    matches_class(class_id as usize, target, space)
}

pub(crate) fn matches_class(
    class_id: usize,
    target: &str,
    space: &Metaspace,
) -> Result<bool, Throwable> {
    let actual = &space.classes[class_id].class_name;
    let loader = space.classes[class_id].loader;
    if matches!(loader, Loader::User(_)) {
        return assignable_in(actual, loader, target, Loader::Application, space);
    }
    if actual == target || space.is_subclass_of(class_id, target) {
        return Ok(true);
    }
    if target.starts_with('[') || primitive(target) || primitive(actual) {
        return Ok(false);
    }
    assignable_from_class(class_id, target, space)
}

#[inline]
pub(crate) fn reference_type(descriptor: &str) -> Option<&str> {
    if descriptor.starts_with('[') {
        return Some(descriptor);
    }
    descriptor.strip_prefix('L')?.strip_suffix(';')
}

pub(crate) fn descriptor_in(
    id: u32,
    descriptor: &str,
    loader: Loader,
    heap: &Heap,
    space: &Metaspace,
) -> Result<bool, Throwable> {
    let Some(target) = reference_type(descriptor) else {
        return Ok(false);
    };
    matches_in(id, target, loader, heap, space)
}

pub(crate) fn check_store(
    array: u32,
    value: u32,
    heap: &Heap,
    space: &Metaspace,
) -> Result<(), Throwable> {
    let (cid, atype, rank) = heap.get_array_info(array);
    // 类编号区分加载器。沿父类链即可确认子类写入，接口和数组协变仍走通用检查。
    if rank == 1 {
        if let Some(component) = cid.filter(|&c| c != UNRESOLVED_COMPONENT) {
            if heap
                .instance_class(value)
                .is_some_and(|actual| space.extends(actual as usize, component as usize))
            {
                return Ok(());
            }
        }
    }
    let base = cid
        .map(|cid| array_base(array, cid, heap, space))
        .transpose()?;
    let loader = reference_loader(array, heap, space);
    let valid = match (rank, base.as_deref()) {
        (1, Some(name)) => matches_in(value, name, loader, heap, space)?,
        (2.., Some(name)) if matches!(loader, Loader::User(_)) => {
            let ty = format!("{}L{name};", "[".repeat(rank as usize - 1));
            matches_in(value, &ty, loader, heap, space)?
        }
        (2.., _) if heap.is_array(value as usize) => {
            matches_array(value, (rank - 1, atype, base.as_deref()), heap, space)?
        }
        _ => false,
    };
    if valid {
        return Ok(());
    }
    let actual = reference_name(value, heap, space)?;
    Err(Exception::ArrayStoreException(actual.replace('/', ".")).into())
}

pub(super) fn target_index(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<u16, Throwable> {
    let frame = stack.last().unwrap();
    let Some(&[_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated type instruction"));
    };
    let index = u16::from_be_bytes([hi, lo]);
    // null 只校验常量池索引，不需要加载目标类。
    if matches!(frame.op_stack.last(), Some(StackFrameValue::Reference(_))) {
        let caller = frame.class;
        if !space.classes.cache(caller).checked_types.contains(&index) {
            super::access::resolve_type(stack, index, heap, space)?;
            space.classes.cache_mut(caller).checked_types.insert(index);
        }
    } else if space.classes[frame.class].class_name_at(index).is_none() {
        return Err(frame.verify_error("Invalid type reference"));
    }
    Ok(index)
}

pub fn instanceof(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let index = target_index(vm_stack, heap, metaspace)?;
    let frame = vm_stack.last_mut().unwrap();
    let target = metaspace.classes[frame.class].class_name_at(index).unwrap();
    let result = match frame.op_stack.last().copied() {
        Some(StackFrameValue::Null) => false,
        Some(StackFrameValue::Reference(id)) => matches_in(
            id,
            target,
            metaspace.classes[frame.class].loader,
            heap,
            metaspace,
        )?,
        _ => {
            return Err(JvmError::class_format(
                &frame.class_name,
                "instanceof requires a reference",
                Some(frame.pc as u32),
            )
            .into())
        }
    };
    frame.replace_top(StackFrameValue::Int(i32::from(result)));
    frame.pc += 3;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classfile::class::{Class, ConstantPoolInfo as Cp};

    #[test]
    fn array_component_zero_is_a_loaded_class() {
        use crate::interpreter::instructions::opcode_array::new_reference_array;
        use crate::native::native_system::check_array_copy;

        let mut space = Metaspace::create();
        let mut heap = Heap::with_limit(4096);
        let mut first = Class::new();
        first.class_name = "First".into();
        crate::classloader::class_loader::register_class(first, &mut heap, &mut space).unwrap();
        let mut array = |name| {
            new_reference_array(Loader::Application, name, &[1], &mut heap, &[], &space).unwrap()
                as u32
        };
        let loaded = array("First");
        let a = array("A");
        let b = array("B");
        let other_a = array("A");

        assert_eq!(heap.get_array_info(loaded).0, Some(0));
        assert_eq!(heap.get_array_info(a).0, Some(UNRESOLVED_COMPONENT));
        assert_eq!(reference_name(loaded, &heap, &space).unwrap(), "[LFirst;");
        assert_eq!(reference_name(a, &heap, &space).unwrap(), "[LA;");
        assert!(!check_array_copy(&heap, loaded, 0, a, 0, 1).unwrap());
        assert!(!check_array_copy(&heap, a, 0, b, 0, 1).unwrap());
        assert!(check_array_copy(&heap, a, 0, other_a, 0, 1).unwrap());
        assert_eq!(space.classes.len(), 1);
    }

    #[test]
    fn registered_class_replaces_read_only_parent_names() {
        let mut space = Metaspace::create();
        space
            .unloaded_parents
            .get_mut()
            .insert("Child".into(), Arc::from(["OldInterface".to_owned()]));
        assert!(assignable("Child", "OldInterface", &space).unwrap());
        assert!(space.classes.is_empty());

        let mut child = Class::new();
        child.class_name = "Child".into();
        let mut heap = Heap::with_limit(4096);
        crate::classloader::class_loader::register_class(child, &mut heap, &mut space).unwrap();
        assert!(space.unloaded_parents.borrow().is_empty());
        assert!(!assignable("Child", "OldInterface", &space).unwrap());
    }

    #[test]
    fn unresolved_parent_is_not_cached_as_a_negative_answer() {
        let mut space = Metaspace::create();
        let mut child = Class::new();
        child.class_name = "Child".into();
        child.constant_pool = vec![Cp::Unusable, Cp::Class(2), Cp::Utf8("MissingParent".into())];
        child.interfaces.push(1);
        space
            .class_map
            .write()
            .unwrap()
            .insert(child.class_name.clone(), 0);
        space.classes.push(child);
        assert!(assignable("Child", "Target", &space).is_err());
        assert!(space.type_checks.borrow().is_empty());
        assert!(space.unloaded_parents.borrow().is_empty());

        let mut parent = Class::new();
        parent.class_name = "MissingParent".into();
        parent.id = 1;
        parent.constant_pool = vec![Cp::Unusable, Cp::Class(2), Cp::Utf8("Target".into())];
        parent.interfaces.push(1);
        space
            .class_map
            .write()
            .unwrap()
            .insert(parent.class_name.clone(), 1);
        space.classes.push(parent);
        assert!(assignable("Child", "Target", &space).unwrap());
        assert!(space.type_checks.borrow()[0]["Target"]);
    }
}
