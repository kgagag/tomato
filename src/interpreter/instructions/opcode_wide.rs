use super::{opcode_load::load_at, opcode_store::store_at};
use crate::common::{
    error::{JvmError, Throwable},
    stack_frame::StackFrame,
    value::StackFrameValue as Value,
};

pub fn wide(frame: &mut StackFrame) -> Result<(), Throwable> {
    let pc = frame.pc;
    let invalid = || {
        JvmError::class_format(
            &frame.class_name,
            "Invalid wide instruction",
            Some(pc as u32),
        )
    };
    let code = frame.code.get(pc..).ok_or_else(invalid)?;
    let [_, opcode, hi, lo, ..] = *code else {
        return Err(invalid().into());
    };
    let index = u16::from_be_bytes([hi, lo]) as usize;
    let width = match opcode {
        0x16 | 0x18 | 0x37 | 0x39 => 2,
        0x15 | 0x17 | 0x19 | 0x36 | 0x38 | 0x3a | 0x84 => 1,
        _ => return Err(invalid().into()),
    };
    if index + width > frame.local.len() {
        return Err(invalid().into());
    }
    match opcode {
        0x15..=0x19 => load_at(frame, opcode, index)?,
        0x36..=0x3a => store_at(frame, opcode, index)?,
        0x84 => {
            let [_, _, _, _, hi, lo, ..] = *code else {
                return Err(invalid().into());
            };
            let delta = i32::from(i16::from_be_bytes([hi, lo]));
            let n = frame.local[index]
                .int_value()
                .ok_or_else(|| frame.verify_error("Invalid wide iinc local"))?;
            frame.local[index] = Value::Int(n.wrapping_add(delta));
        }
        _ => unreachable!(),
    }
    frame.pc += if opcode == 0x84 { 6 } else { 4 };
    Ok(())
}
