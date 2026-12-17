use crate::common::{
    error::{Exception, JvmError, Throwable},
    stack_frame::StackFrame,
    value::StackFrameValue,
};

// 单线程解释器只处理操作数、空引用和指令长度，尚不跟踪锁的所有权。
fn consume_monitor(frame: &mut StackFrame) -> Result<(), Throwable> {
    match frame.op_stack.pop() {
        Some(StackFrameValue::Reference(_)) => {
            frame.pc += 1;
            Ok(())
        }
        Some(StackFrameValue::Null) => Err(Exception::null_pointer("Null monitor").into()),
        _ => Err(JvmError::class_format(
            &frame.class_name,
            "Monitor instruction requires a reference",
            Some(frame.pc as u32),
        )
        .into()),
    }
}

pub fn monitorenter(frame: &mut StackFrame) -> Result<(), Throwable> {
    consume_monitor(frame)
}

pub fn monitorexit(frame: &mut StackFrame) -> Result<(), Throwable> {
    consume_monitor(frame)
}
