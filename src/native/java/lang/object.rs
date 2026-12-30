use crate::{
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::{push_stack_frame, StackFrame},
        value::StackFrameValue,
    },
    interpreter::instructions::opcode_instanceof::{
        matches_reference, reference_loader, reference_name,
    },
    runtime::{
        heap::{Heap, UNRESOLVED_COMPONENT},
        metaspace::Metaspace,
    },
    utils::java,
};

// 登记和主动排空队列均执行 rt.jar 的 Java 代码。Finalizer.<clinit> 启动守护线程。
pub(crate) fn call_finalizer(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
    name: &str,
    descriptor: &str,
) -> Result<(), Throwable> {
    let class = "java/lang/ref/Finalizer";
    crate::classloader::class_loader::init_class(&class.into(), stack, heap, metaspace)?;
    let method = metaspace
        .get_method_from_pool(class, name, descriptor)
        .ok_or_else(|| JvmError::NoSuchMethodError {
            class_name: class.into(),
            method_name: name.into(),
            method_descriptor: Some(descriptor.into()),
            message: "Missing Finalizer method".into(),
        })?;
    push_stack_frame(stack, method)
}

pub(crate) fn register_finalizer(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    call_finalizer(stack, heap, metaspace, "register", "(Ljava/lang/Object;)V")
}

pub fn clone_object(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let StackFrameValue::Reference(id) = stack.last_mut().unwrap().pop_reference()? else {
        return Err(Exception::null_pointer("Object.clone").into());
    };
    let mut register = false;
    let copy = if heap.is_array(id as usize) {
        let (component, atype, rank) = heap.get_array_info(id);
        let len = heap.get_array_length(id);
        let copy = if rank == 1 && atype != 12 {
            heap.alloc(stack, metaspace).basic_array(atype, len, rank)?
        } else {
            let copy = heap.alloc(stack, metaspace).reference_array(
                component.unwrap_or(0),
                len,
                rank,
                atype,
            )?;
            if component == Some(UNRESOLVED_COMPONENT) {
                let name = heap.unresolved_component(id)?;
                heap.unresolved_components
                    .lock()
                    .unwrap()
                    .insert(copy as u32, name);
            }
            copy
        };
        heap.copy_array(id, 0, copy as u32, 0, len as usize);
        copy
    } else {
        let class_id = heap.get_object_class_id(id as usize)? as usize;
        let class = &metaspace.classes[class_id];
        if !matches_reference(id, "java/lang/Cloneable", heap, metaspace)? {
            let name = class.class_name.replace('/', ".");
            return Err(Exception::CloneNotSupportedException(name).into());
        }
        register = class.has_finalizer;
        heap.alloc(stack, metaspace).clone_instance(id, class)?
    };
    stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Reference(copy as u32));
    if register {
        // clone 不执行构造器。保留返回值，复制一份作为 register 的参数。
        stack
            .last_mut()
            .unwrap()
            .op_stack
            .push(StackFrameValue::Reference(copy as u32));
        register_finalizer(stack, heap, metaspace)?;
    }
    Ok(())
}

pub fn hash_code(frame: &mut StackFrame, heap: &Heap) -> Result<(), Throwable> {
    // Object.hashCode 的空接收者已经由调用指令拦截，identityHashCode(null) 返回 0。
    let hash = match frame.pop_reference()? {
        StackFrameValue::Reference(id) => heap.identity_hash(id),
        _ => 0,
    };
    frame.op_stack.push(StackFrameValue::Int(hash));
    Ok(())
}

pub fn get_class(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let StackFrameValue::Reference(id) = vm_stack.last_mut().unwrap().pop_reference()? else {
        return Err(Exception::null_pointer("Object.getClass").into());
    };
    let name = reference_name(id, heap, metaspace)?;
    let class = java::resolved_mirror(
        reference_loader(id, heap, metaspace),
        &name,
        vm_stack,
        heap,
        metaspace,
    )?;
    vm_stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Reference(class));
    Ok(())
}
