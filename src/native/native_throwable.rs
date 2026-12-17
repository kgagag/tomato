use crate::{
    classloader::class_loader, common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue}, runtime::{heap::Heap, metaspace::Metaspace}
};

pub fn fill_in_stack_trace( vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace) -> Result<(), Throwable> {
    // JDK 8 的 fillInStackTrace(int) 消耗 dummy 参数，保留 this 作为返回值。
    // 当前仅支持构造异常对象，暂不采集调用栈。
    vm_stack.last_mut().unwrap().op_stack.pop();
    Ok(())
}
