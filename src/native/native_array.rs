use crate::{
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    interpreter::instructions::opcode_array::{checked_length, new_reference_array},
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

pub fn get_length(frame: &mut StackFrame, heap: &Heap) -> Result<(), Throwable> {
    let Some(StackFrameValue::Reference(id)) = frame.op_stack.pop() else {
        return Err(Exception::null_pointer("Array.getLength").into());
    };
    if !heap.is_array(id as usize) {
        return Err(Exception::IllegalArgumentException("Argument is not an array".into()).into());
    }
    frame.op_stack.push(StackFrameValue::Int(heap.get_array_length(id) as i32));
    Ok(())
}

pub fn new_array(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let length = frame.op_stack.pop().unwrap();
    let Some(StackFrameValue::Reference(component)) = frame.op_stack.pop() else {
        return Err(Exception::null_pointer("Null component type").into());
    };
    let len = checked_length(length)?;
    let class = &metaspace.classes[heap.get_object_class_id(component as usize)? as usize];
    let name = heap.get_field_ptr(component, class.field_info["name"].offset)
        .ok_or_else(|| Exception::null_pointer("Missing component name"))?;
    let name = java::convert_to_rust_string(StackFrameValue::Reference(name), vm_stack, heap, metaspace)?;
    let atype = match name.as_str() {
        "boolean" => 4,
        "char" => 5,
        "float" => 6,
        "double" => 7,
        "byte" => 8,
        "short" => 9,
        "int" => 10,
        "long" => 11,
        "void" => return Err(Exception::IllegalArgumentException("void array".into()).into()),
        _ => 12,
    };
    let id = if atype == 12 {
        new_reference_array(name.replace('.', "/"), len, heap, metaspace)?
    } else {
        heap.create_basic_array(atype, len, 1)?
    };
    vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(id as u32));
    Ok(())
}
