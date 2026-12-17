use crate::{
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::{as_i32, number_to_u32tuple, StackFrameValue as Value},
    },
    utils::u8c::{u32_tuple_to_f64, u32_tuple_to_i64},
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
    let code = &frame.code[pc..];
    let [_, opcode, hi, lo, ..] = *code else {
        return Err(invalid().into());
    };
    let index = u16::from_be_bytes([hi, lo]) as usize;
    let width = match opcode {
        0x16 | 0x18 | 0x37 | 0x39 => 2,
        0x15 | 0x17 | 0x19 | 0x36 | 0x38 | 0x3a | 0x84 => 1,
        _ => return Err(invalid().into()),
    };
    let local = frame
        .local
        .get_mut(index..index + width)
        .ok_or_else(invalid)?;
    match opcode {
        0x15 | 0x17 | 0x19 => frame.op_stack.push(local[0]),
        0x16 | 0x18 => {
            let [Value::U32(low), Value::U32(high)] = *local else {
                return Err(invalid().into());
            };
            frame.op_stack.push(if opcode == 0x16 {
                Value::Long(u32_tuple_to_i64((low, high)))
            } else {
                Value::Double(u32_tuple_to_f64((low, high)))
            });
        }
        0x36 | 0x38 | 0x3a => local[0] = frame.op_stack.pop().ok_or_else(invalid)?,
        0x37 | 0x39 => {
            let value = frame.op_stack.pop().ok_or_else(invalid)?;
            if !matches!(
                (opcode, value),
                (0x37, Value::Long(_)) | (0x39, Value::Double(_))
            ) {
                return Err(invalid().into());
            }
            let (low, high) = number_to_u32tuple(&value);
            local.copy_from_slice(&[Value::U32(low), Value::U32(high)]);
        }
        0x84 => {
            let [_, _, _, _, hi, lo, ..] = *code else {
                return Err(invalid().into());
            };
            let delta = i32::from(i16::from_be_bytes([hi, lo]));
            local[0] = Value::Int(as_i32(&local[0])?.wrapping_add(delta));
        }
        _ => unreachable!(),
    }
    frame.pc += if opcode == 0x84 { 6 } else { 4 };
    Ok(())
}
