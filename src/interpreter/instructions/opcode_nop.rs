use crate::common::{error::Throwable, stack_frame::StackFrame};

pub fn nop(frame: &mut StackFrame) -> Result<(), Throwable> {
    frame.pc += 1;
    Ok(())
}
