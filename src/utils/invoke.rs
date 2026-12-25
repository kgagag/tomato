use crate::{
    common::{
        error::{JvmError, Throwable},
        stack_frame::create_stack_frame,
    },
    interpreter::instructions::op_code::do_opcode,
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub fn invoke(
    id: usize,
    method_name: String,
    thread_object: u32,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let class_name = &metaspace.classes[id].class_name;
    let method = metaspace
        .declared_method(id, &method_name, "()V")
        .map(|index| metaspace.method_at(index));
    let Some(method) = method else {
        return Ok(());
    };
    let mut frame = create_stack_frame(method).ok_or_else(|| {
        JvmError::class_format(class_name, format!("Missing Code for {method_name}"), None)
    })?;
    frame.thread_object = thread_object;
    do_opcode(&mut vec![frame], heap, metaspace)
}
