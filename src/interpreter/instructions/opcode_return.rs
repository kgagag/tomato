
use crate::common::{
    error::Throwable,
    stack_frame::StackFrame,
    value::StackFrameValue,
};

pub fn _return(vm_stack:&mut Vec<StackFrame>) ->Result<(),Throwable>{
    //let frame_index = vm_stack.len() - 1;
    //vm_stack[frame_index].pc += 1;
    vm_stack.pop();
    Ok(())
}

pub fn ireturn(vm_stack:&mut Vec<StackFrame>) ->Result<(),Throwable>{
    let frame_index = vm_stack.len() - 1;
    vm_stack[frame_index].pc += 1;
    let v: StackFrameValue = vm_stack[frame_index].op_stack.pop().unwrap();
    vm_stack.pop();
    let frame_index: usize = vm_stack.len() - 1;
    vm_stack[frame_index].op_stack.push(v);
    Ok(())
}

pub fn lreturn(vm_stack:&mut Vec<StackFrame>) ->Result<(),Throwable>{
    let frame_index = vm_stack.len() - 1;
    vm_stack[frame_index].pc += 1;
    let v: StackFrameValue = vm_stack[frame_index].op_stack.pop().unwrap();
    vm_stack.pop();
    let frame_index: usize = vm_stack.len() - 1;
    vm_stack[frame_index].op_stack.push(v);
    Ok(())
}

pub fn freturn(vm_stack:&mut Vec<StackFrame>) ->Result<(),Throwable>{
    let frame_index = vm_stack.len() - 1;
    vm_stack[frame_index].pc += 1;
    let v: StackFrameValue = vm_stack[frame_index].op_stack.pop().unwrap();
    vm_stack.pop();
    let frame_index: usize = vm_stack.len() - 1;
    vm_stack[frame_index].op_stack.push(v);
    Ok(())
}

pub fn dreturn(vm_stack:&mut Vec<StackFrame>) ->Result<(),Throwable>{
    let frame_index = vm_stack.len() - 1;
    vm_stack[frame_index].pc += 1;
    let v: StackFrameValue = vm_stack[frame_index].op_stack.pop().unwrap();
    vm_stack.pop();
    let frame_index: usize = vm_stack.len() - 1;
    vm_stack[frame_index].op_stack.push(v);
    Ok(())
}

pub fn areturn(vm_stack:&mut Vec<StackFrame>) ->Result<(),Throwable>{
    let frame_index = vm_stack.len() - 1;
    vm_stack[frame_index].pc += 1;
    let v: StackFrameValue = vm_stack[frame_index].op_stack.pop().unwrap();
    vm_stack.pop();
    let frame_index: usize = vm_stack.len() - 1;
    vm_stack[frame_index].op_stack.push(v);
   Ok(())
}
