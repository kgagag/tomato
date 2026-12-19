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
    let frame = &vm_stack[frame_index];
    let caller = frame.class;
    let Some(&[_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated type instruction"));
    };
    let index = u16::from_be_bytes([hi, lo]);
    let target = if let Some(&id) = metaspace.classes[caller].new_classes.get(&index) {
        id
    } else {
        let name = metaspace.classes[caller]
            .class_name_at(index)
            .ok_or_else(|| frame.verify_error("Invalid type reference"))?
            .clone();
        let class = class_loader::find_class(&name, vm_stack, heap, metaspace)?;
        let id = class.id;
        if !metaspace.classes[caller].serialization_accessor {
            super::access::check_class(&vm_stack[frame_index].class_name, &metaspace.classes[id])?;
        }
        metaspace.classes[caller].new_classes.insert(index, id);
        id
    };
    // 解析成功不代表初始化成功，尤其是 <clinit> 递归执行 new 时。
    if metaspace.classes[target].init_state != InitState::Initialized {
        let name = metaspace.classes[target].class_name.clone();
        class_loader::init_class(&name, vm_stack, heap, metaspace)?;
    }
    let id = heap.alloc(vm_stack, metaspace).object(target)? as u32;
    vm_stack[frame_index]
        .op_stack
        .push(StackFrameValue::Reference(id));
    vm_stack[frame_index].pc += 3;
    Ok(())
}
