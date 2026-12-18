use crate::{
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    interpreter::instructions::opcode_array::{
        allocate_dimensions, checked_length, new_reference_array,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

pub fn get_length(frame: &mut StackFrame, heap: &Heap) -> Result<(), Throwable> {
    let StackFrameValue::Reference(id) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("Array.getLength").into());
    };
    if !heap.is_array(id as usize) {
        return Err(Exception::IllegalArgumentException("Argument is not an array".into()).into());
    }
    frame
        .op_stack
        .push(StackFrameValue::Int(heap.get_array_length(id) as i32));
    Ok(())
}

pub fn new_array(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let length = frame.pop_operand()?;
    let StackFrameValue::Reference(component) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("Null component type").into());
    };
    // 两个重载分别传入 int 和 int[]。先检查所有维度，即使外层长度为 0。
    let single;
    let mut dimensions = Vec::new();
    let lengths: &[u32] = match length {
        StackFrameValue::Null => return Err(Exception::null_pointer("Null dimensions").into()),
        StackFrameValue::Reference(array) => {
            let count = heap.get_array_length(array);
            if !(1..=255).contains(&count) {
                return Err(
                    Exception::IllegalArgumentException("Invalid array dimensions".into()).into(),
                );
            }
            for i in 0..count as usize {
                let (_, value) = heap.get_basic_array_element(array, i);
                let n = value.ok_or_else(|| {
                    Exception::IllegalArgumentException("Invalid dimension".into())
                })?;
                dimensions.push(checked_length(n as i32)?);
            }
            &dimensions
        }
        value => {
            let n = value
                .int_value()
                .ok_or_else(|| frame.verify_error("Expected int array length"))?;
            single = [checked_length(n)?];
            &single
        }
    };
    let class = &metaspace.classes[heap.get_object_class_id(component as usize)? as usize];
    let name = heap
        .get_field_ptr(component, class.field_info["name"].offset)
        .ok_or_else(|| Exception::null_pointer("Missing component name"))?;
    let name =
        java::convert_to_rust_string(StackFrameValue::Reference(name), vm_stack, heap, metaspace)?;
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
        new_reference_array(&name.replace('.', "/"), lengths, heap, vm_stack, metaspace)?
    } else {
        allocate_dimensions(heap, vm_stack, metaspace, None, lengths.len() as u8, atype, lengths)?
    };
    vm_stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Reference(id as u32));
    Ok(())
}
