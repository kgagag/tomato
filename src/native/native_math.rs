use crate::common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue};

pub fn unary(frame: &mut StackFrame, op: fn(f64) -> f64) -> Result<(), Throwable> {
    let value = frame.popf64();
    frame.op_stack.push(StackFrameValue::Double(op(value)));
    Ok(())
}

pub fn binary(frame: &mut StackFrame, op: fn(f64, f64) -> f64) -> Result<(), Throwable> {
    let right = frame.popf64();
    let left = frame.popf64();
    frame.op_stack.push(StackFrameValue::Double(op(left, right)));
    Ok(())
}

pub fn pow(base: f64, exponent: f64) -> f64 {
    if base.abs() == 1.0 && !exponent.is_finite() {
        return f64::NAN;
    }
    base.powf(exponent)
}

pub fn ieee_remainder(x: f64, y: f64) -> f64 {
    let r = x % y;
    let divisor = y.abs();
    // 比较距相邻倍数的距离，避免将极小的除数直接折半。等距时选偶数商。
    let distance = divisor - r.abs();
    if r.abs() > distance || (r.abs() == distance && x.abs() % (2.0 * divisor) >= divisor) {
        r - divisor.copysign(r)
    } else {
        r
    }
}

// Java 的位转换方法返回有符号 int/long，保留符号位和 NaN 载荷。
pub fn float_to_raw_int_bits(frame: &mut StackFrame) {
    let Some(StackFrameValue::Float(value)) = frame.op_stack.pop() else {
        panic!("floatToRawIntBits requires a float");
    };
    frame
        .op_stack
        .push(StackFrameValue::Int(value.to_bits() as i32));
}

pub fn int_bits_to_float(frame: &mut StackFrame) {
    let bits = frame.popi64() as u32;
    frame
        .op_stack
        .push(StackFrameValue::Float(f32::from_bits(bits)));
}

pub fn double_to_raw_long_bits(frame: &mut StackFrame) {
    let Some(StackFrameValue::Double(value)) = frame.op_stack.pop() else {
        panic!("doubleToRawLongBits requires a double");
    };
    frame
        .op_stack
        .push(StackFrameValue::Long(value.to_bits() as i64));
}

pub fn long_bits_to_double(frame: &mut StackFrame) {
    let bits = frame.popi64() as u64;
    frame
        .op_stack
        .push(StackFrameValue::Double(f64::from_bits(bits)));
}
