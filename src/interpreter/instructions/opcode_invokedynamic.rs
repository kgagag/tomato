//! Java 8 的 invokedynamic。链接发生在第一次执行时，每次调用只传入本次捕获的值。
use super::opcode_field::write_value;
use crate::{
    classloader::{class_loader, lambda},
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub fn invokedynamic(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last().unwrap();
    let invalid = || {
        JvmError::class_format(
            &frame.class_name,
            "Invalid invokedynamic",
            Some(frame.pc as u32),
        )
    };
    let Some([hi, lo, 0, 0]) = frame.code.get(frame.pc + 1..frame.pc + 5) else {
        return Err(invalid().into());
    };
    let index = u16::from_be_bytes([*hi, *lo]);
    // 同一个常量池项可以被多个不同的调用点引用。
    let site = (frame.class, frame.method_id, frame.pc);
    let sites = space.dynamic_sites.clone();
    let linked = sites.lock().unwrap().get(&site).cloned();
    let id = if let Some(result) = linked {
        result?
    } else {
        // 自定义加载器本身也可能使用 lambda，不能持有调用点锁回调 Java。
        let linked = lambda::link(&space.classes[frame.class], index, space).and_then(|class| {
            for name in class.interface_names() {
                let id =
                    crate::classloader::loader::resolve(class.loader, &name, stack, heap, space)?;
                if !space.classes[id].is_interface() {
                    return Err(JvmError::BootstrapMethodError {
                        method_name: "invokedynamic".into(),
                        cause: None,
                        message: format!("{name} is not an interface"),
                    }
                    .into());
                }
            }
            Ok(class)
        });
        // Java 异常对象由当前线程持有，不能将裸对象编号长期留在共享缓存中。
        if let Err(Throwable::JavaObject(id)) = &linked {
            return Err(Throwable::JavaObject(*id));
        }
        let mut sites = sites.lock().unwrap();
        sites
            .entry(site)
            .or_insert_with(|| {
                linked.and_then(|class| class_loader::register_class(class, heap, space))
            })
            .clone()?
    };
    if !space.classes[id].init.initialized() {
        class_loader::init_class_id(id, stack, heap, space)?;
    }
    let class = &space.classes[id];
    let frame = stack.last().unwrap();
    let start = frame
        .op_stack
        .len()
        .checked_sub(class.field_info.len())
        .ok_or_else(|| {
            JvmError::class_format(&frame.class_name, "Missing captured values", None)
        })?;
    let object = heap.alloc(stack, space).object(id)? as u32;
    let frame = stack.last_mut().unwrap();
    for (field, &value) in class.field_info.values().zip(&frame.op_stack[start..]) {
        write_value(heap, object, field.offset, &field.data_type, value)?;
    }
    frame.op_stack.truncate(start);
    frame.op_stack.push(StackFrameValue::Reference(object));
    if space.jit.as_ref().is_some_and(|j| j.tiered) && class.init.initialized() {
        space
            .classes
            .cache_mut(frame.class)
            .lambdas
            .insert((frame.method_id, frame.pc), id);
    }
    frame.pc += 5;
    Ok(())
}
