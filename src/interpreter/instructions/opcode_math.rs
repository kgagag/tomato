use crate::common::{
    error::{Exception, Throwable},
    stack_frame::StackFrame,
    value::StackFrameValue::{self, *},
};

#[cold]
fn divide_by_zero() -> Throwable {
    Exception::ArithmeticException("/ by zero".to_string()).into()
}

#[inline]
pub fn iadd(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    frame.replace_pair(Int(a.wrapping_add(b)));
    Ok(())
}

#[inline]
pub fn ladd(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), Long(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_pair(Long(a.wrapping_add(b)));
    Ok(())
}

#[inline]
pub fn fadd(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Float(a), Float(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };
    frame.replace_pair(Float(a + b));
    Ok(())
}

#[inline]
pub fn dadd(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Double(a), Double(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };
    frame.replace_pair(Double(a + b));
    Ok(())
}

#[inline]
pub fn isub(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    frame.replace_pair(Int(a.wrapping_sub(b)));
    Ok(())
}

#[inline]
pub fn lsub(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), Long(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_pair(Long(a.wrapping_sub(b)));
    Ok(())
}

#[inline]
pub fn fsub(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Float(a), Float(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };
    frame.replace_pair(Float(a - b));
    Ok(())
}

#[inline]
pub fn dsub(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Double(a), Double(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };
    frame.replace_pair(Double(a - b));
    Ok(())
}

#[inline]
pub fn imul(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    frame.replace_pair(Int(a.wrapping_mul(b)));
    Ok(())
}

#[inline]
pub fn lmul(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), Long(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_pair(Long(a.wrapping_mul(b)));
    Ok(())
}

#[inline]
pub fn fmul(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Float(a), Float(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };
    frame.replace_pair(Float(a * b));
    Ok(())
}

#[inline]
pub fn dmul(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Double(a), Double(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };
    frame.replace_pair(Double(a * b));
    Ok(())
}

#[inline]
pub fn idiv(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    if b == 0 {
        return Err(divide_by_zero());
    }
    frame.replace_pair(Int(a.wrapping_div(b)));
    Ok(())
}

#[inline]
pub fn ldiv(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), Long(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    if b == 0 {
        return Err(divide_by_zero());
    }
    frame.replace_pair(Long(a.wrapping_div(b)));
    Ok(())
}

#[inline]
pub fn fdiv(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Float(a), Float(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };
    frame.replace_pair(Float(a / b));
    Ok(())
}

#[inline]
pub fn ddiv(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Double(a), Double(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };
    frame.replace_pair(Double(a / b));
    Ok(())
}

#[inline]
pub fn irem(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    if b == 0 {
        return Err(divide_by_zero());
    }
    frame.replace_pair(Int(a.wrapping_rem(b)));
    Ok(())
}

#[inline]
pub fn lrem(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), Long(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    if b == 0 {
        return Err(divide_by_zero());
    }
    frame.replace_pair(Long(a.wrapping_rem(b)));
    Ok(())
}

#[inline]
pub fn frem(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Float(a), Float(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };
    frame.replace_pair(Float(a % b));
    Ok(())
}

#[inline]
pub fn drem(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Double(a), Double(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };
    frame.replace_pair(Double(a % b));
    Ok(())
}

#[inline]
pub fn ishl(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    frame.replace_pair(Int(a.wrapping_shl(b as u32)));
    Ok(())
}

#[inline]
pub fn lshl(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), distance] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    let b = distance
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_pair(Long(a.wrapping_shl(b as u32)));
    Ok(())
}

#[inline]
pub fn ishr(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    frame.replace_pair(Int(a.wrapping_shr(b as u32)));
    Ok(())
}

#[inline]
pub fn lshr(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), distance] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    let b = distance
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_pair(Long(a.wrapping_shr(b as u32)));
    Ok(())
}

#[inline]
pub fn iushr(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    frame.replace_pair(Int((a as u32).wrapping_shr(b as u32) as i32));
    Ok(())
}

#[inline]
pub fn lushr(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), distance] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    let b = distance
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_pair(Long((a as u64).wrapping_shr(b as u32) as i64));
    Ok(())
}

#[inline]
pub fn iand(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    frame.replace_pair(Int(a & b));
    Ok(())
}

#[inline]
pub fn land(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), Long(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_pair(Long(a & b));
    Ok(())
}

#[inline]
pub fn ior(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    frame.replace_pair(Int(a | b));
    Ok(())
}

#[inline]
pub fn lor(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), Long(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_pair(Long(a | b));
    Ok(())
}

#[inline]
pub fn ixor(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (a, b) = frame.int_pair()?;
    frame.replace_pair(Int(a ^ b));
    Ok(())
}

#[inline]
pub fn lxor(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(a), Long(b)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_pair(Long(a ^ b));
    Ok(())
}

pub fn ineg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let v = frame.operands::<1>()?[0]
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_top(Int(v.wrapping_neg()));
    frame.pc += 1;
    Ok(())
}

pub fn lneg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_top(Long(v.wrapping_neg()));
    frame.pc += 1;
    Ok(())
}

pub fn fneg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Float(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };
    frame.replace_top(Float(-v));
    frame.pc += 1;
    Ok(())
}

pub fn dneg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Double(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };
    frame.replace_top(Double(-v));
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
