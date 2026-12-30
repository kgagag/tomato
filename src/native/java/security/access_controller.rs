use crate::{
    classfile::class::MethodAccessFlag,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::{push_stack_frame, StackFrame},
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

// Tomato 没有安全上下文。按 PrivilegedAction 的擦除签名调用 run，
// 保留原调用帧，由解释器处理返回值和异常。
pub fn do_privileged(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let Some(StackFrameValue::Reference(id)) = frame.op_stack.last().copied() else {
        return Err(Exception::null_pointer("Null PrivilegedAction").into());
    };
    let class_id = heap.get_object_class_id(id as usize)?;
    let owner = metaspace.classes[class_id as usize].class_name.clone();
    let method = metaspace
        .lookup_method(class_id as usize, "run", "()Ljava/lang/Object;")
        .map(|index| metaspace.method_at(index));
    let method = method
        .filter(|m| !MethodAccessFlag::Abstract.is_set(m.access_flag))
        .ok_or_else(|| JvmError::AbstractMethodError {
            class_name: owner,
            method_name: "run".into(),
            message: "Missing PrivilegedAction.run".into(),
        })?;
    if MethodAccessFlag::Native.is_set(method.access_flag) {
        return super::native::run_native(&method.clone(), stack, heap, metaspace);
    }
    push_stack_frame(stack, method)
}
