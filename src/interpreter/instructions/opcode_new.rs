use crate::{
    classfile::class::InitState,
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
    let class = class_loader::find_class(&name, vm_stack, heap, metaspace)?;
    super::access::check_class(&vm_stack[frame_index].class_name, class)?;
    let target = class.id;
    if class.init_state != InitState::Initialized {
        class_loader::init_class(&name, vm_stack, heap, metaspace)?;
    }
    let id = heap.alloc(vm_stack, metaspace).object(target)? as u32;
    vm_stack[frame_index]
        .op_stack
        .push(StackFrameValue::Reference(id));
    vm_stack[frame_index].pc += 3;
    Ok(())
}
