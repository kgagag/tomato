use crate::common::{
    error::{Exception, JvmError, Throwable},
    stack_frame::StackFrame,
    value::StackFrameValue,
};

pub fn athrow(frame: &mut StackFrame) -> Result<(), Throwable> {
    match frame.op_stack.pop() {
        Some(StackFrameValue::Reference(id)) => Err(Throwable::JavaObject(id)),
        Some(StackFrameValue::Null) => Err(Exception::null_pointer("throw null").into()),
        _ => Err(JvmError::class_format(
            &frame.class_name,
            "athrow requires a reference",
            Some(frame.instruction_pc as u32),
        )
        .into()),
    }
}
