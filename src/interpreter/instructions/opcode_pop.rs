use super::opcode_dup::group_start;
use crate::common::{error::Throwable, stack_frame::StackFrame};

fn discard(frame: &mut StackFrame, slots: usize) -> Result<(), Throwable> {
    let start = group_start(frame, frame.op_stack.len(), slots)?;
    frame.op_stack.truncate(start);
    frame.pc += 1;
    Ok(())
}

pub fn pop(frame: &mut StackFrame) -> Result<(), Throwable> {
    discard(frame, 1)
}

pub fn pop2(frame: &mut StackFrame) -> Result<(), Throwable> {
    discard(frame, 2)
}
