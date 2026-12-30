use super::opcode_instanceof::descriptor_in;
use crate::common::{
    error::{JvmError, Throwable},
    stack_frame::StackFrame,
    value::StackFrameValue as Value,
};
use crate::runtime::{heap::Heap, metaspace::Metaspace};

pub fn _return(stack: &mut Vec<StackFrame>) -> Result<(), Throwable> {
    let frame = stack
        .last()
        .ok_or_else(|| JvmError::class_format("", "Missing return frame", None))?;
    if !frame.descriptor.ends_with(")V") {
        return Err(frame.verify_error("Expected a return value"));
    }
    frame.freeze_constructor();
    StackFrame::pop_recycled(stack);
    Ok(())
}

// 只有 areturn 需要访问堆，数值返回仍然只操作当前线程的栈。
pub(crate) fn areturn(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack
        .last()
        .ok_or_else(|| JvmError::class_format("", "Missing return frame", None))?;
    if let Some(Value::Reference(id)) = frame.op_stack.last() {
        let (_, target) = frame
            .descriptor
            .rsplit_once(')')
            .ok_or_else(|| frame.verify_error("Invalid return descriptor"))?;
        if !descriptor_in(*id, target, space.classes[frame.class].loader, heap, space)? {
            return Err(frame.verify_error("Wrong reference return type"));
        }
    }
    return_value(stack, 0xb0)
}

pub fn return_value(stack: &mut Vec<StackFrame>, opcode: u8) -> Result<(), Throwable> {
    let Some((callee, callers)) = stack.split_last_mut() else {
        return Err(JvmError::class_format("", "Missing return frame", None).into());
    };
    let caller = callers
        .last_mut()
        .ok_or_else(|| callee.verify_error("Missing caller"))?;
    let value = callee.pop_operand()?;
    // 基本类型返回值的描述符只有一个字节。数组和对象仍按完整类型检查。
    let result = match callee.descriptor.as_bytes() {
        [.., b')', ty] => Some(*ty),
        _ => callee
            .descriptor
            .rsplit_once(')')
            .and_then(|(_, ret)| ret.as_bytes().first().copied()),
    };
    let invalid =
        || callee.verify_error("Return instruction or value does not match method descriptor");
    let value = match (opcode, result, value) {
        (0xac, Some(ty), v) => v.narrow_int(ty).ok_or_else(invalid)?,
        (0xad, Some(b'J'), Value::Long(_))
        | (0xae, Some(b'F'), Value::Float(_))
        | (0xaf, Some(b'D'), Value::Double(_))
        | (0xb0, Some(b'L' | b'['), Value::Reference(_) | Value::Null) => value,
        _ => return Err(invalid()),
    };
    caller.op_stack.push(value);
    StackFrame::pop_recycled(stack);
    Ok(())
}
