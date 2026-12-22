//! 字段和方法共用 JVM 的 public、private、protected 访问标志。
use crate::{
    classfile::class::{Class, MethodAccessFlag as Access},
    classloader::class_loader,
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub(super) fn same_package(a: &str, b: &str) -> bool {
    a.rsplit_once('/').map(|p| p.0) == b.rsplit_once('/').map(|p| p.0)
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
pub(crate) fn check_class(caller: &str, class: &Class) -> Result<(), Throwable> {
    if !Access::Public.is_set(class.access_flags) && !same_package(caller, &class.class_name) {
        return Err(denied(&class.class_name, "", "class", caller));
    }
    Ok(())
}

// 类型引用只加载、不初始化。数组的访问权限由最内层元素类决定。
pub(super) fn resolve_type(
    frame: &StackFrame,
    index: u16,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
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
    let loaded = space.class_map.read().unwrap().get(target).copied();
    let class = if let Some(id) = loaded {
        &space.classes[id]
    } else {
        class_loader::find_class(&target.to_owned(), &mut Vec::new(), heap, space)?
    };
    check_class(&frame.class_name, class)
}

pub(super) fn check_member(
    frame: &StackFrame,
    space: &Metaspace,
    declaring: &str,
    name: &str,
    flags: u16,
    kind: &str,
    receiver: Option<&str>,
) -> Result<(), Throwable> {
    if Access::Public.is_set(flags) || frame.class_name == declaring {
        return Ok(());
    }
    // Lambda 的转发方法使用创建调用点的类所持有的访问权限。
    let caller = space.classes[frame.class]
        .lambda_host
        .unwrap_or(frame.class);
    let caller = &space.classes[caller].class_name;
    if caller == declaring {
        return Ok(());
    }
    if !Access::Private.is_set(flags) {
        if same_package(caller, declaring) {
            return Ok(());
        }
        if Access::Protected.is_set(flags) && space.is_subclass(caller, declaring) {
            if let Some(actual) = receiver {
                if actual != caller && !space.is_subclass(actual, caller) {
                    return Err(frame.verify_error("Invalid protected receiver"));
                }
            }
            return Ok(());
        }
    }
    Err(denied(declaring, name, kind, caller))
}
