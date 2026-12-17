
use crate::common::{
    error::Throwable,
    stack_frame::StackFrame,
    value::{self, StackFrameValue},
};

pub fn _return(vm_stack:&mut Vec<StackFrame>) ->Result<(),Throwable>{
    //let frame_index = vm_stack.len() - 1;
    //vm_stack[frame_index].pc += 1;
    vm_stack.pop();
    Ok(())
}

fn test_result_line(class_name: &str, result: i32) -> Option<String> {
    // Math.min、Integer.intValue 等也可能返回与 tomato.test.Result 相同的整数。
    if !class_name.starts_with("tomato/test/") {
        return None;
    }
    let status = match result {
        20240325 => "passed",
        20240324 => "failed",
        _ => return None,
    };
    Some(format!("{class_name} {status}"))
}

pub fn ireturn(vm_stack:&mut Vec<StackFrame>) ->Result<(),Throwable>{
    let frame_index = vm_stack.len() - 1;
    vm_stack[frame_index].pc += 1;
    let v: StackFrameValue = vm_stack[frame_index].op_stack.pop().unwrap();
    if let Some(line) = test_result_line(&vm_stack[frame_index].class_name, value::as_i32(&v)?) {
        eprintln!("{line}");
    }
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

#[cfg(test)]
mod tests {
    use super::test_result_line;

    #[test]
    fn only_test_classes_report_plain_result_lines() {
        let name = "tomato/test/Test99";
        assert_eq!(test_result_line(name, 20240325).as_deref(), Some("tomato/test/Test99 passed"));
        assert_eq!(test_result_line(name, 20240324).as_deref(), Some("tomato/test/Test99 failed"));
        assert_eq!(test_result_line(name, 42), None);
        assert_eq!(test_result_line("java/lang/Math", 20240325), None);
        assert_eq!(test_result_line("java/lang/Integer", 20240324), None);
    }
}
