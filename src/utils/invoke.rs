use crate::{
    common::{
        error::{JvmError, Throwable},
        stack_frame::create_stack_frame,
    },
    interpreter::instructions::op_code::do_opcode,
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub fn invoke(
    class_name: &String,
    method_name: String,
    thread_object: u32,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let method = if method_name == "<clinit>" {
        metaspace.get_method_from_pool(class_name, &method_name, "()V")
    } else {
        let id = metaspace
            .class_map
            .read()
            .unwrap()
            .get(class_name)
            .copied()
            .ok_or_else(|| JvmError::no_class_def_found(class_name, "Class not loaded", None))?;
        metaspace.classes[id]
            .method_info
            .iter()
            .find(|m| m.method_name == method_name)
    };
    let Some(method) = method else {
        return Ok(());
    };
    let mut frame = create_stack_frame(method).ok_or_else(|| {
        JvmError::class_format(class_name, format!("Missing Code for {method_name}"), None)
    })?;
    frame.thread_object = thread_object;
    do_opcode(&mut vec![frame], heap, metaspace)
}
