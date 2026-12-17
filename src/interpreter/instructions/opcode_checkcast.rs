use super::opcode_instanceof::{assignable, reference_name, target_name};
use crate::{
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub fn checkcast(frame: &mut StackFrame, heap: &Heap, space: &Metaspace) -> Result<(), Throwable> {
    let target = target_name(frame, space)?;
    // 成功时保留原引用，null 也可转换为任意引用类型。
    match frame.op_stack.last() {
        Some(StackFrameValue::Null) => {}
        Some(StackFrameValue::Reference(id)) => {
            let actual = reference_name(*id, heap, space)?;
            if !assignable(&actual, target, space)? {
                return Err(Exception::class_cast(actual, target, "Incompatible cast").into());
            }
        }
        _ => {
            return Err(JvmError::class_format(
                &frame.class_name,
                "checkcast requires a reference",
                Some(frame.pc as u32),
            )
            .into())
        }
    }
    frame.pc += 3;
    Ok(())
}
