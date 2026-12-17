use super::opcode_dup::group_start;
use crate::common::{error::Throwable, stack_frame::StackFrame};

pub fn swap(frame: &mut StackFrame) -> Result<(), Throwable> {
    let top = group_start(frame, frame.op_stack.len(), 1)?;
    let below = group_start(frame, top, 1)?;
    frame.op_stack.swap(below, top);
    frame.pc += 1;
    Ok(())
}
