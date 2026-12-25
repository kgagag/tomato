//! 字段和方法共用 JVM 的 public、private、protected 访问标志。
use crate::{
    classfile::class::{Class, MethodAccessFlag as Access},
    classloader::loader,
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub(super) fn same_package(a: &Class, b: &Class) -> bool {
    a.loader == b.loader
        && a.class_name.rsplit_once('/').map(|p| p.0) == b.class_name.rsplit_once('/').map(|p| p.0)
}

pub(super) fn denied(owner: &str, name: &str, kind: &str, caller: &str) -> Throwable {
    JvmError::IllegalAccessError {
        class_name: owner.into(),
        member_name: name.into(),
        member_type: kind.into(),
        message: format!("Access denied to {caller}"),
    }
    .into()
}

// 检查常量池里引用的类。公开子类可以继承非公开父类的 public 成员。
pub(crate) fn check_class(caller: &Class, class: &Class) -> Result<(), Throwable> {
    if !Access::Public.is_set(class.access_flags) && !same_package(caller, class) {
        return Err(denied(&class.class_name, "", "class", &caller.class_name));
    }
    Ok(())
}

// 类型引用只加载、不初始化。数组的访问权限由最内层元素类决定。
pub(super) fn resolve_type(
    stack: &mut Vec<StackFrame>,
    index: u16,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last().unwrap();
    let caller = frame.class;
    let name = space.classes[frame.class]
        .class_name_at(index)
        .ok_or_else(|| frame.verify_error("Invalid type reference"))?;
    let target = if name.starts_with('[') {
        let (_, _, component) = super::opcode_array::array_type(name).ok_or_else(|| {
            JvmError::class_format(
                &frame.class_name,
                "Invalid array descriptor",
                Some(frame.pc as u32),
            )
        })?;
        let Some(component) = component else {
            return Ok(());
        };
        component
    } else {
        name.as_str()
    };
    let loader = space.classes[caller].loader;
    let cache = (matches!(loader, loader::Loader::User(_))
        && !space
            .classes
            .cache(caller)
            .resolved_types
            .contains_key(target))
    .then(|| target.to_owned());
    let id = match space.loaded(loader, target) {
        Some(id) => id,
        None => loader::resolve(loader, &target.to_owned(), stack, heap, space)?,
    };
    check_class(&space.classes[caller], &space.classes[id])?;
    if let Some(name) = cache {
        space
            .classes
            .cache_mut(caller)
            .resolved_types
            .insert(name, id);
    }
    Ok(())
}

pub(super) fn check_member(
    frame: &StackFrame,
    space: &Metaspace,
    declaring: usize,
    name: &str,
    flags: u16,
    kind: &str,
    receiver: Option<usize>,
) -> Result<(), Throwable> {
    if Access::Public.is_set(flags) || frame.class == declaring {
        return Ok(());
    }
    // Lambda 的转发方法使用创建调用点的类所持有的访问权限。
    let caller = space.classes[frame.class]
        .lambda_host
        .unwrap_or(frame.class);
    if caller == declaring {
        return Ok(());
    }
    if !Access::Private.is_set(flags) {
        if same_package(&space.classes[caller], &space.classes[declaring]) {
            return Ok(());
        }
        if Access::Protected.is_set(flags) && space.extends(caller, declaring) {
            if let Some(actual) = receiver {
                if !space.extends(actual, caller) {
                    return Err(frame.verify_error("Invalid protected receiver"));
                }
            }
            return Ok(());
        }
    }
    Err(denied(
        &space.classes[declaring].class_name,
        name,
        kind,
        &space.classes[caller].class_name,
    ))
}
