use crate::common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue as Value};

// istore 到 astore 的索引编码与 load 对称。
#[inline]
pub fn store(frame: &mut StackFrame, opcode: u8) -> Result<(), Throwable> {
    if (0x36..=0x3a).contains(&opcode) {
        let index = *frame
            .code
            .get(frame.pc + 1)
            .ok_or_else(|| frame.verify_error("Truncated store"))?;
        store_at(frame, opcode, index as usize)?;
        frame.pc += 2;
    } else {
        let short = opcode
            .checked_sub(0x3b)
            .ok_or_else(|| frame.verify_error("Invalid store"))?;
        store_at(frame, 0x36 + short / 4, (short % 4) as usize)?;
        frame.pc += 1;
    }
    Ok(())
}

#[inline]
pub(super) fn store_at(frame: &mut StackFrame, opcode: u8, index: usize) -> Result<(), Throwable> {
    let value = *frame
        .op_stack
        .last()
        .ok_or_else(|| frame.verify_error("Operand stack underflow"))?;
    match (opcode, value) {
        (0x36, v) if v.int_value().is_some() => {} // istore
        (0x38, Value::Float(_)) | (0x3a, Value::Reference(_) | Value::Null) => {}
        (0x37, Value::Long(_)) | (0x39, Value::Double(_)) => {}
        _ => return Err(frame.verify_error("Invalid operand for store")),
    };
    frame.store_local(index, value)?;
    frame.op_stack.pop();
    Ok(())
}
