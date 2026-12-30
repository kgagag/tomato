use crate::{
    classloader::class_loader::init_class,
    common::{
        error::{JvmError, Throwable},
        stack_frame::{push_stack_frame, StackFrame},
        value::StackFrameValue::{Int, Long, Reference},
    },
    interpreter::instructions::opcode_array::new_reference_array,
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

// 按启动选项选择唯一的收集器。由 JDK 构造并缓存对应的 MXBean。
pub(super) fn memory_beans(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let pool = op == "getMemoryPools0";
    let (interface, owner, descriptor, name) = if pool {
        (
            "java/lang/management/MemoryPoolMXBean",
            "sun/management/MemoryPoolImpl",
            "(Ljava/lang/String;ZJJ)V",
            "Tomato Heap",
        )
    } else {
        (
            "java/lang/management/MemoryManagerMXBean",
            "sun/management/GarbageCollectorImpl",
            "(Ljava/lang/String;)V",
            if heap.concurrent().is_some() {
                "Tomato Concurrent GC"
            } else {
                "Tomato Full GC"
            },
        )
    };
    let class = init_class(&owner.to_owned(), stack, heap, space)?.id;
    let array = new_reference_array(
        crate::classloader::loader::Loader::Bootstrap,
        interface,
        &[1],
        heap,
        stack,
        space,
    )? as u32;
    let bean = heap.alloc(stack, space).object(class)? as u32;
    let label = java::create_string_object(name.into(), stack, heap, space)?;
    heap.put_array_element(array, 0, bean.into());
    let ctor = space
        .get_method_from_pool(owner, "<init>", descriptor)
        .ok_or_else(|| JvmError::no_such_method(owner, "<init>", descriptor))?;
    let frame = stack.last_mut().unwrap();
    frame
        .op_stack
        .extend([Reference(array), Reference(bean), Reference(label)]);
    if pool {
        // 堆内存池，暂不支持用量阈值通知。
        frame.op_stack.extend([Int(1), Long(-1), Long(-1)]);
    }
    push_stack_frame(stack, ctor)
}
