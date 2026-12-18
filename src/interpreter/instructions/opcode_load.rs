use crate::common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue as Value};

// iload 到 aload 带一个索引字节。其后的短指令每种类型占四个连续操作码。
#[inline]
pub fn load(frame: &mut StackFrame, opcode: u8) -> Result<(), Throwable> {
    if (0x15..=0x19).contains(&opcode) {
        let index = *frame
            .code
            .get(frame.pc + 1)
            .ok_or_else(|| frame.verify_error("Truncated load"))?;
        load_at(frame, opcode, index as usize)?;
        frame.pc += 2;
    } else {
        let short = opcode
            .checked_sub(0x1a)
            .ok_or_else(|| frame.verify_error("Invalid load"))?;
        load_at(frame, 0x15 + short / 4, (short % 4) as usize)?;
        frame.pc += 1;
    }
    Ok(())
}

#[inline]
pub(super) fn load_at(frame: &mut StackFrame, opcode: u8, index: usize) -> Result<(), Throwable> {
    let invalid = || frame.verify_error("Invalid local variable for load");
    let value = *frame.local.get(index).ok_or_else(invalid)?;
    let result = match (opcode, value) {
        (0x15, v) if v.int_value().is_some() => v, // iload
        (0x17, Value::Float(_)) => value,
        (0x19, Value::Reference(_) | Value::Null) => value,
        (0x16, Value::Long(_)) | (0x18, Value::Double(_)) => {
            // 后一槽被其他 store 覆盖后，原来的宽值也不再有效。
            if frame.local.get(index + 1) != Some(&Value::WideTail) {
                return Err(invalid());
            }
            value
        }
        _ => return Err(invalid()),
    };
    frame.op_stack.push(result);
    Ok(())
}
