use crate::{
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

pub fn desired_assertion_status0(frame: &mut StackFrame) {
    frame.op_stack.pop();
    // 暂时默认不开启
    frame.op_stack.push(StackFrameValue::Int(0))
}

pub fn for_name(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let sfv = vm_stack[frame_index].op_stack.pop().unwrap();
    let rust_string = java::convert_to_rust_string(sfv, vm_stack, heap, metaspace)?;
    let class_reference_id = java::create_class_object(&rust_string, vm_stack, heap, metaspace)?;
    vm_stack[frame_index]
        .op_stack
        .push(StackFrameValue::Reference(class_reference_id));
    Ok(())
}

pub fn get_primitive_class(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let value = vm_stack.last_mut().unwrap().op_stack.pop().unwrap();
    let name = java::convert_to_rust_string(value, vm_stack, heap, metaspace)?;
    match name.as_str() {
        "boolean" | "byte" | "char" | "short" | "int" | "long" | "float" | "double" | "void" => {}
        _ => return Err(Exception::IllegalArgumentException(name).into()),
    }
    let id = java::create_class_object(&name, vm_stack, heap, metaspace)?;
    vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(id));
    Ok(())
}
