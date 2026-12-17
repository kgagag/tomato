use crate::common::{
    error::{JvmError, Throwable},
    stack_frame::StackFrame,
    value::StackFrameValue,
};

// 操作数栈用一个枚举值表示 long/double，但 dup、pop 的宽度按 JVM 槽位计算。
pub(super) fn group_start(
    frame: &StackFrame,
    end: usize,
    slots: usize,
) -> Result<usize, Throwable> {
    let invalid = || {
        JvmError::class_format(
            &frame.class_name,
            "Invalid operand stack shape",
            Some(frame.pc as u32),
        )
    };
    let mut start = end;
    let mut remaining = slots;
    while remaining != 0 {
        start = start.checked_sub(1).ok_or_else(invalid)?;
        let width = match frame.op_stack[start] {
            StackFrameValue::Long(_) | StackFrameValue::Double(_) | StackFrameValue::U64(_) => 2,
            _ => 1,
        };
        remaining = remaining.checked_sub(width).ok_or_else(invalid)?;
    }
    Ok(start)
}

fn duplicate(frame: &mut StackFrame, slots: usize, below: usize) -> Result<(), Throwable> {
    let end = frame.op_stack.len();
    let top = group_start(frame, end, slots)?;
    let insert = group_start(frame, top, below)?;
    frame.op_stack.extend_from_within(top..end);
    frame.op_stack[insert..].rotate_right(end - top);
    frame.pc += 1;
    Ok(())
}

pub fn dup(frame: &mut StackFrame) -> Result<(), Throwable> {
    duplicate(frame, 1, 0)
}

pub fn dup2(frame: &mut StackFrame) -> Result<(), Throwable> {
    duplicate(frame, 2, 0)
}

pub fn dup_x1(frame: &mut StackFrame) -> Result<(), Throwable> {
    duplicate(frame, 1, 1)
}

pub fn dup_x2(frame: &mut StackFrame) -> Result<(), Throwable> {
    duplicate(frame, 1, 2)
}

pub fn dup2_x1(frame: &mut StackFrame) -> Result<(), Throwable> {
    duplicate(frame, 2, 1)
}

pub fn dup2_x2(frame: &mut StackFrame) -> Result<(), Throwable> {
    duplicate(frame, 2, 2)
}
