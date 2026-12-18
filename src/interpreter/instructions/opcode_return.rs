use crate::common::{
    error::{JvmError, Throwable},
    stack_frame::StackFrame,
    value::StackFrameValue as Value,
};

pub fn _return(stack: &mut Vec<StackFrame>) -> Result<(), Throwable> {
    stack.pop();
    Ok(())
}

pub fn return_value(stack: &mut Vec<StackFrame>, opcode: u8) -> Result<(), Throwable> {
    let Some((callee, callers)) = stack.split_last_mut() else {
        return Err(JvmError::class_format("", "Missing return frame", None).into());
    };
    let caller = callers
        .last_mut()
        .ok_or_else(|| callee.verify_error("Missing caller"))?;
    let value = callee.pop_operand()?;
    match (opcode, value) {
        (0xac, v) if v.int_value().is_some() => {} // ireturn
        (0xad, Value::Long(_))
        | (0xae, Value::Float(_))
        | (0xaf, Value::Double(_))
        | (0xb0, Value::Reference(_) | Value::Null) => {}
        _ => return Err(callee.verify_error("Invalid return value")),
    }
    caller.op_stack.push(value);
    stack.pop();
    Ok(())
}
