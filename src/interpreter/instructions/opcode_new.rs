use crate::{
    classloader::class_loader,
    common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue},
    runtime::{heap::Heap, metaspace::Metaspace},
};

/**
 * 创建对象的指令
 */
pub fn _new(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let name = super::opcode_instanceof::target_name(&vm_stack[frame_index], metaspace)?.to_owned();
    let target = class_loader::init_class(&name, vm_stack, heap, metaspace)?;
    let id = heap.create_object(target)? as u32;
    vm_stack[frame_index]
        .op_stack
        .push(StackFrameValue::Reference(id));
    vm_stack[frame_index].pc += 3;
    Ok(())
}
