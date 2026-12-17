use crate::common::{
    error::{JvmError, Throwable},
    stack_frame::StackFrame,
};

fn jump(frame: &mut StackFrame, offset: i32) -> Result<(), Throwable> {
    let target = frame
        .pc
        .checked_add_signed(offset as isize)
        .filter(|&pc| pc < frame.code.len())
        .ok_or_else(|| {
            JvmError::class_format(
                &frame.class_name,
                "Invalid jump target",
                Some(frame.pc as u32),
            )
        })?;
    frame.pc = target;
    Ok(())
}

pub fn goto(frame: &mut StackFrame) -> Result<(), Throwable> {
    let [_, a, b, ..] = frame.code[frame.pc..] else {
        return Err(JvmError::class_format(
            &frame.class_name,
            "Truncated goto",
            Some(frame.pc as u32),
        )
        .into());
    };
    jump(frame, i32::from(i16::from_be_bytes([a, b])))
}

pub fn goto_w(frame: &mut StackFrame) -> Result<(), Throwable> {
    let [_, a, b, c, d, ..] = frame.code[frame.pc..] else {
        return Err(JvmError::class_format(
            &frame.class_name,
            "Truncated goto_w",
            Some(frame.pc as u32),
        )
        .into());
    };
    jump(frame, i32::from_be_bytes([a, b, c, d]))
}

pub fn jsr(frame: &mut StackFrame) -> Result<(), Throwable> {
    let _ = frame;
    Ok(())
}

pub fn ret(_frame: &mut StackFrame) -> Result<(), Throwable> {
    Ok(())
}
