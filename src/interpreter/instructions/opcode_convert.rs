use crate::common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue::*};

pub fn i2l(frame: &mut StackFrame) -> Result<(), Throwable> {
    let v = frame.operands::<1>()?[0]
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_top(Long(v as i64));
    frame.pc += 1;
    Ok(())
}

pub fn i2f(frame: &mut StackFrame) -> Result<(), Throwable> {
    let v = frame.operands::<1>()?[0]
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_top(Float(v as f32));
    frame.pc += 1;
    Ok(())
}

pub fn i2d(frame: &mut StackFrame) -> Result<(), Throwable> {
    let v = frame.operands::<1>()?[0]
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_top(Double(v as f64));
    frame.pc += 1;
    Ok(())
}

pub fn l2i(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_top(Int(v as i32));
    frame.pc += 1;
    Ok(())
}

pub fn l2f(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_top(Float(v as f32));
    frame.pc += 1;
    Ok(())
}

pub fn l2d(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Long(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };
    frame.replace_top(Double(v as f64));
    frame.pc += 1;
    Ok(())
}

pub fn f2i(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Float(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };
    frame.replace_top(Int(v as i32));
    frame.pc += 1;
    Ok(())
}

pub fn f2l(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Float(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };
    frame.replace_top(Long(v as i64));
    frame.pc += 1;
    Ok(())
}

pub fn f2d(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Float(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };
    frame.replace_top(Double(v as f64));
    frame.pc += 1;
    Ok(())
}

pub fn d2i(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Double(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };
    frame.replace_top(Int(v as i32));
    frame.pc += 1;
    Ok(())
}

pub fn d2l(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Double(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };
    frame.replace_top(Long(v as i64));
    frame.pc += 1;
    Ok(())
}

pub fn d2f(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[Double(v)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };
    frame.replace_top(Float(v as f32));
    frame.pc += 1;
    Ok(())
}

pub fn i2b(frame: &mut StackFrame) -> Result<(), Throwable> {
    let v = frame.operands::<1>()?[0]
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_top(Int(v as i8 as i32));
    frame.pc += 1;
    Ok(())
}

pub fn i2c(frame: &mut StackFrame) -> Result<(), Throwable> {
    let v = frame.operands::<1>()?[0]
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_top(Int(v as u16 as i32));
    frame.pc += 1;
    Ok(())
}

pub fn i2s(frame: &mut StackFrame) -> Result<(), Throwable> {
    let v = frame.operands::<1>()?[0]
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    frame.replace_top(Int(v as i16 as i32));
    frame.pc += 1;
    Ok(())
}
