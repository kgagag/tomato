use crate::common::{stack_frame::StackFrame, value::StackFrameValue};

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
