use crate::common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue};

pub fn bipush(frame: &mut StackFrame) -> Result<(), Throwable> {
    let Some(&[_, value, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated bipush"));
    };
    frame
        .op_stack
        .push(StackFrameValue::Int(value as i8 as i32));
    frame.pc += 2;
    Ok(())
}

pub fn sipush(frame: &mut StackFrame) -> Result<(), Throwable> {
    let Some(&[_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated sipush"));
    };
    frame
        .op_stack
        .push(StackFrameValue::Int(i16::from_be_bytes([hi, lo]) as i32));
    frame.pc += 3;
    Ok(())
}
