use crate::{
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    interpreter::instructions::opcode_instanceof::{assignable, reference_name},
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

pub fn clone_object(
    frame: &mut StackFrame,
    heap: &mut Heap,
    metaspace: &Metaspace,
) -> Result<(), Throwable> {
    let Some(StackFrameValue::Reference(id)) = frame.op_stack.pop() else {
        return Err(Exception::null_pointer("Object.clone").into());
    };
    let copy = if heap.is_array(id as usize) {
        let (component, atype, rank) = heap.get_array_info(id);
        let len = heap.get_array_length(id);
        let copy = if rank == 1 && atype != 12 {
            heap.create_basic_array(atype, len, rank)?
        } else {
            heap.create_reference_array(component.unwrap_or(0), len, rank, atype)?
        };
        if let Some(name) = heap.unresolved_components.get(&id).cloned() {
            heap.unresolved_components.insert(copy as u32, name);
        }
        for i in 0..len as usize {
            let (_, value) = heap.get_array_element(id, i);
            heap.put_array_element(copy as u32, i, value.unwrap_or(0));
        }
        copy
    } else {
        let class_id = heap.get_object_class_id(id as usize)? as usize;
        let class = &metaspace.classes[class_id];
        if !assignable(&class.class_name, "java/lang/Cloneable", metaspace)? {
            let name = class.class_name.replace('/', ".");
            return Err(Exception::CloneNotSupportedException(name).into());
        }
        heap.clone_instance(id, class)?
    };
    frame.op_stack.push(StackFrameValue::Reference(copy as u32));
    Ok(())
}

pub fn hash_code(frame: &mut StackFrame) {
    let sfv: StackFrameValue = frame.op_stack.pop().unwrap();
    match sfv {
        StackFrameValue::Reference(id) => frame.op_stack.push(StackFrameValue::Int(id as i32)),
        // Object.hashCode 的空接收者已由调用指令拦截。identityHashCode(null) 返回 0。
        StackFrameValue::Null => frame.op_stack.push(StackFrameValue::Int(0)),
        _ => panic!(),
    }
}

pub fn get_class(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let Some(StackFrameValue::Reference(id)) = vm_stack.last_mut().unwrap().op_stack.pop() else {
        return Err(Exception::null_pointer("Object.getClass").into());
    };
    let name = reference_name(id, heap, metaspace)?;
    let class = java::create_class_object(&name, vm_stack, heap, metaspace)?;
    vm_stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Reference(class));
    Ok(())
}
