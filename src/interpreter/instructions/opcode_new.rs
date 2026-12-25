use crate::{
    classloader::class_loader,
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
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
    let target = if let Some(&id) = metaspace.classes.cache(caller).new_classes.get(&index) {
        id
    } else {
        let name = metaspace.classes[caller]
            .class_name_at(index)
            .ok_or_else(|| frame.verify_error("Invalid type reference"))?
            .clone();
        let id = crate::classloader::loader::resolve(
            metaspace.classes[caller].loader,
            &name,
            vm_stack,
            heap,
            metaspace,
        )?;
        let class = &metaspace.classes[id];
        if !metaspace.classes[caller].serialization_accessor {
            super::access::check_class(&metaspace.classes[caller], class)?;
        }
        // 先检查访问权限，再拒绝不可实例化的类，不能触发它的 <clinit>。
        const ACC_ABSTRACT: u16 = 0x0400;
        if class.is_interface() || class.access_flags & ACC_ABSTRACT != 0 {
            return Err(JvmError::InstantiationError {
                class_name: name,
                reason: "Abstract class or interface".into(),
                message: "Cannot instantiate class".into(),
            }
            .into());
        }
        metaspace
            .classes
            .cache_mut(caller)
            .new_classes
            .insert(index, id);
        id
    };
    // 解析成功不代表初始化成功，尤其是 <clinit> 递归执行 new 时。
    if !metaspace.classes[target].init.initialized() {
        class_loader::init_class_id(target, vm_stack, heap, metaspace)?;
    }
    let id = heap.alloc(vm_stack, metaspace).object(target)? as u32;
    vm_stack[frame_index]
        .op_stack
        .push(StackFrameValue::Reference(id));
    vm_stack[frame_index].pc += 3;
    Ok(())
}
