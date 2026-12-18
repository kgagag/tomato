use crate::common::{
    error::{Exception, Throwable},
    stack_frame::StackFrame,
    value::StackFrameValue,
};

pub fn iadd(frame: &mut StackFrame) -> Result<(), Throwable> {
    let right = frame.pop_int()?;
    let left = frame.pop_int()?;
    frame
        .op_stack
        .push(StackFrameValue::Int(left.wrapping_add(right)));
    frame.pc += 1;
    Ok(())
}

pub fn fadd(frame: &mut StackFrame) -> Result<(), Throwable> {
    let i1 = frame.pop_float()?;
    let i2 = frame.pop_float()?;
    let result = i1 + i2;
    frame.op_stack.push(StackFrameValue::Float(result));
    frame.pc += 1;
    Ok(())
}

pub fn dadd(frame: &mut StackFrame) -> Result<(), Throwable> {
    let i1 = frame.pop_double()?;
    let i2 = frame.pop_double()?;
    let result = i1 + i2;
    frame.op_stack.push(StackFrameValue::Double(result));
    frame.pc += 1;
    Ok(())
}

pub fn ladd(frame: &mut StackFrame) -> Result<(), Throwable> {
    let right = frame.pop_long()?;
    let left = frame.pop_long()?;
    frame
        .op_stack
        .push(StackFrameValue::Long(left.wrapping_add(right)));
    frame.pc += 1;
    Ok(())
}

pub fn isub(frame: &mut StackFrame) -> Result<(), Throwable> {
    let i2 = frame.pop_int()?;
    let i1 = frame.pop_int()?;
    let result = i1.wrapping_sub(i2);
    frame.op_stack.push(StackFrameValue::Int(result));
    frame.pc += 1;
    Ok(())
}

pub fn fsub(frame: &mut StackFrame) -> Result<(), Throwable> {
    let f2 = frame.pop_float()?;
    let f1 = frame.pop_float()?;
    let result = f1 - f2;
    frame.op_stack.push(StackFrameValue::Float(result));
    frame.pc += 1;
    Ok(())
}

pub fn dsub(frame: &mut StackFrame) -> Result<(), Throwable> {
    let d2 = frame.pop_double()?;
    let d1 = frame.pop_double()?;
    let result = d1 - d2;
    frame.op_stack.push(StackFrameValue::Double(result));
    frame.pc += 1;
    Ok(())
}

pub fn lsub(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_long()?;
    let l1 = frame.pop_long()?;
    let result = l1.wrapping_sub(l2);
    frame.op_stack.push(StackFrameValue::Long(result));
    frame.pc += 1;
    Ok(())
}

pub fn fmul(frame: &mut StackFrame) -> Result<(), Throwable> {
    let f2 = frame.pop_float()?;
    let f1 = frame.pop_float()?;
    let result = f1 * f2;
    frame.op_stack.push(StackFrameValue::Float(result));
    frame.pc += 1;
    Ok(())
}

pub fn imul(frame: &mut StackFrame) -> Result<(), Throwable> {
    let right = frame.pop_int()?;
    let left = frame.pop_int()?;
    frame
        .op_stack
        .push(StackFrameValue::Int(left.wrapping_mul(right)));
    frame.pc += 1;
    Ok(())
}

pub fn lmul(frame: &mut StackFrame) -> Result<(), Throwable> {
    let right = frame.pop_long()?;
    let left = frame.pop_long()?;
    frame
        .op_stack
        .push(StackFrameValue::Long(left.wrapping_mul(right)));
    frame.pc += 1;
    Ok(())
}

pub fn dmul(frame: &mut StackFrame) -> Result<(), Throwable> {
    let d2 = frame.pop_double()?;
    let d1 = frame.pop_double()?;
    let result = d1 * d2;
    frame.op_stack.push(StackFrameValue::Double(result));
    frame.pc += 1;
    Ok(())
}

pub fn idiv(frame: &mut StackFrame) -> Result<(), Throwable> {
    let i2 = frame.pop_int()?;
    let i1 = frame.pop_int()?;
    if i2 == 0 {
        return Err(Exception::ArithmeticException("/ by zero".to_string()).into());
    }
    let result = i1.wrapping_div(i2);

    frame.op_stack.push(StackFrameValue::Int(result));
    frame.pc += 1;
    Ok(())
}

pub fn fdiv(frame: &mut StackFrame) -> Result<(), Throwable> {
    let f2 = frame.pop_float()?;
    let f1 = frame.pop_float()?;
    let result = f1 / f2;
    frame.op_stack.push(StackFrameValue::Float(result));
    frame.pc += 1;
    Ok(())
}

pub fn ddiv(frame: &mut StackFrame) -> Result<(), Throwable> {
    let d2 = frame.pop_double()?;
    let d1 = frame.pop_double()?;
    let result = d1 / d2;
    frame.op_stack.push(StackFrameValue::Double(result));
    frame.pc += 1;
    Ok(())
}

pub fn ldiv(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_long()?;
    let l1 = frame.pop_long()?;
    if l2 == 0 {
        return Err(Exception::ArithmeticException("/ by zero".to_string()).into());
    }
    let result = l1.wrapping_div(l2);
    frame.op_stack.push(StackFrameValue::Long(result));
    frame.pc += 1;
    Ok(())
}

pub fn irem(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_int()?;
    let l1 = frame.pop_int()?;
    if l2 == 0 {
        return Err(Exception::ArithmeticException("/ by zero".to_string()).into());
    }
    let result = l1.wrapping_rem(l2);
    frame.op_stack.push(StackFrameValue::Int(result));
    frame.pc += 1;
    Ok(())
}

pub fn frem(frame: &mut StackFrame) -> Result<(), Throwable> {
    let f2 = frame.pop_float()?;
    let f1 = frame.pop_float()?;
    let result = f1 % f2;
    frame.op_stack.push(StackFrameValue::Float(result));
    frame.pc += 1;
    Ok(())
}

pub fn lrem(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_long()?;
    let l1 = frame.pop_long()?;
    if l2 == 0 {
        return Err(Exception::ArithmeticException("/ by zero".to_string()).into());
    }
    let result = l1.wrapping_rem(l2);
    frame.op_stack.push(StackFrameValue::Long(result));
    frame.pc += 1;
    Ok(())
}

pub fn drem(frame: &mut StackFrame) -> Result<(), Throwable> {
    let d2 = frame.pop_double()?;
    let d1 = frame.pop_double()?;
    let result = d1 % d2;
    frame.op_stack.push(StackFrameValue::Double(result));
    frame.pc += 1;
    Ok(())
}

// 取负
pub fn ineg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let i = frame.pop_int()?;
    frame.op_stack.push(StackFrameValue::Int(i.wrapping_neg()));
    frame.pc += 1;
    Ok(())
}

pub fn lneg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l = frame.pop_long()?;
    frame.op_stack.push(StackFrameValue::Long(l.wrapping_neg()));
    frame.pc += 1;
    Ok(())
}

pub fn fneg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let f = frame.pop_float()?;
    frame.op_stack.push(StackFrameValue::Float(-f));
    frame.pc += 1;
    Ok(())
}

pub fn dneg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let d = frame.pop_double()?;
    frame.op_stack.push(StackFrameValue::Double(-d));
    frame.pc += 1;
    Ok(())
}

pub fn ishl(frame: &mut StackFrame) -> Result<(), Throwable> {
    let distance = frame.pop_int()? as u32;
    let value = frame.pop_int()?;
    let result = value.wrapping_shl(distance);
    frame.op_stack.push(StackFrameValue::Int(result));
    frame.pc += 1;
    Ok(())
}

pub fn lshl(frame: &mut StackFrame) -> Result<(), Throwable> {
    let distance = frame.pop_int()? as u32;
    let value = frame.pop_long()?;
    let result = value.wrapping_shl(distance);
    frame.op_stack.push(StackFrameValue::Long(result));
    frame.pc += 1;
    Ok(())
}

pub fn ishr(frame: &mut StackFrame) -> Result<(), Throwable> {
    let distance = frame.pop_int()? as u32;
    let value = frame.pop_int()?;
    let result = value.wrapping_shr(distance);
    frame.op_stack.push(StackFrameValue::Int(result));
    frame.pc += 1;
    Ok(())
}

pub fn lshr(frame: &mut StackFrame) -> Result<(), Throwable> {
    let distance = frame.pop_int()? as u32;
    let value = frame.pop_long()?;
    let result = value.wrapping_shr(distance);
    frame.op_stack.push(StackFrameValue::Long(result));
    frame.pc += 1;
    Ok(())
}

pub fn iushr(frame: &mut StackFrame) -> Result<(), Throwable> {
    let distance = frame.pop_int()? as u32;
    let value = frame.pop_int()? as u32;
    let result = value.wrapping_shr(distance) as i32;
    frame.op_stack.push(StackFrameValue::Int(result));
    frame.pc += 1;
    Ok(())
}

pub fn lushr(frame: &mut StackFrame) -> Result<(), Throwable> {
    let distance = frame.pop_int()? as u32;
    let value = frame.pop_long()? as u64;
    let result = value.wrapping_shr(distance) as i64;
    frame.op_stack.push(StackFrameValue::Long(result));
    frame.pc += 1;
    Ok(())
}

pub fn iand(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_int()?;
    let l1 = frame.pop_int()?;
    frame.op_stack.push(StackFrameValue::Int(l1 & l2));
    frame.pc += 1;
    Ok(())
}

pub fn land(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_long()?;
    let l1 = frame.pop_long()?;
    frame.op_stack.push(StackFrameValue::Long(l1 & l2));
    frame.pc += 1;
    Ok(())
}

pub fn ior(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_int()?;
    let l1 = frame.pop_int()?;
    frame.op_stack.push(StackFrameValue::Int(l1 | l2));
    frame.pc += 1;
    Ok(())
}

pub fn lor(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_long()?;
    let l1 = frame.pop_long()?;
    frame.op_stack.push(StackFrameValue::Long(l1 | l2));
    frame.pc += 1;
    Ok(())
}

pub fn ixor(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_int()?;
    let l1 = frame.pop_int()?;
    frame.op_stack.push(StackFrameValue::Int(l1 ^ l2));
    frame.pc += 1;
    Ok(())
}

pub fn lxor(frame: &mut StackFrame) -> Result<(), Throwable> {
    let l2 = frame.pop_long()?;
    let l1 = frame.pop_long()?;
    frame.op_stack.push(StackFrameValue::Long(l1 ^ l2));
    frame.pc += 1;
    Ok(())
}

pub fn iinc(frame: &mut StackFrame) -> Result<(), Throwable> {
    let Some(&[_, index, delta, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated iinc"));
    };
    let index = usize::from(index);
    let value = frame
        .local
        .get(index)
        .and_then(|v| v.int_value())
        .ok_or_else(|| frame.verify_error("Invalid iinc local"))?;
    frame.local[index] = StackFrameValue::Int(value.wrapping_add(i32::from(delta as i8)));
    frame.pc += 3;
    Ok(())
}
