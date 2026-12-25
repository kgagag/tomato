//! Java exceptions retain one heap identity throughout stack unwinding.
use crate::{
    classfile::class::{AttributeInfo, CodeAttribute},
    classloader::class_loader::init_class,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

fn code<'a>(frame: &StackFrame, metaspace: &'a Metaspace) -> Option<&'a CodeAttribute> {
    let class = &metaspace.classes[frame.class];
    class
        .method_info
        .iter()
        .find(|m| m.method_name == frame.method_name && m.descriptor == frame.descriptor)?
        .attributes
        .iter()
        .find_map(|a| match a {
            AttributeInfo::Code(c) => Some(c),
            _ => None,
        })
}

// Most built-in exceptions are in java.lang; keep package exceptions here.
pub fn class_name(error: &Throwable) -> String {
    let package = match error {
        Throwable::Exception(
            Exception::IOException { .. }
            | Exception::FileNotFoundException { .. }
            | Exception::SyncFailedException(_),
        )
        | Throwable::Error(JvmError::IOError { .. }) => "java/io",
        Throwable::Exception(Exception::ConcurrentModificationException(_)) => "java/util",
        Throwable::Exception(
            Exception::SocketTimeoutException(_)
            | Exception::ConnectException(_)
            | Exception::UnknownHostException(_),
        ) => "java/net",
        Throwable::Exception(Exception::TimeoutException(_)) => "java/util/concurrent",
        Throwable::Exception(Exception::DataFormatException(_)) => "java/util/zip",
        Throwable::Exception(Exception::ParseException { .. }) => "java/text",
        Throwable::Exception(Exception::SQLException { .. }) => "java/sql",
        _ => "java/lang",
    };
    format!("{}/{}", package, error.type_name())
}

// 堆完全耗尽时，创建异常本身也会失败。启动时预留一个无栈轨迹的实例。
pub fn reserve_oom(heap: &mut Heap, metaspace: &mut Metaspace) -> Result<(), Throwable> {
    let name = "java/lang/OutOfMemoryError".into();
    let class_id = init_class(&name, &mut Vec::new(), heap, metaspace)?.id;
    let id = heap.alloc(&[], metaspace).object(class_id)? as u32;
    let fields = &metaspace.classes[metaspace.class_id("java/lang/Throwable")].field_info;
    heap.put_field_u32(id, fields["cause"].offset, id);
    heap.roots.world.emergency.set(id).unwrap();
    Ok(())
}

// <clinit> 抛出的 Error 原样传播，其他异常保留为包装异常的 cause。
pub(crate) fn initialization_error(
    cause: u32,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let name = &metaspace.classes[heap.get_class(cause) as usize].class_name;
    if name == "java/lang/Error" || metaspace.is_subclass(name, "java/lang/Error") {
        return Err(Throwable::JavaObject(cause));
    }

    // 嵌套解释器的栈已经退出，创建包装异常时仍需保活原异常。
    let base = heap.roots.enter();
    heap.roots.temporary.push(cause);
    let result = (|| {
        let class = init_class(
            &"java/lang/ExceptionInInitializerError".into(),
            stack,
            heap,
            metaspace,
        )?;
        let offset = class.field_info["exception"].offset;
        let class_id = class.id;
        let id = heap.alloc(stack, metaspace).object(class_id)? as u32;
        heap.put_field_reference(id, offset, cause);
        crate::native::native_throwable::capture(id, stack, heap, metaspace, false)?;
        Err(Throwable::JavaObject(id))
    })();
    heap.roots.leave(base);
    result
}

fn materialize(
    error: Throwable,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<u32, Throwable> {
    if let Throwable::JavaObject(id) = error {
        return Ok(id);
    }
    let name = class_name(&error);
    let class_id = init_class(&name, stack, heap, metaspace)?.id;
    let id = heap.alloc(stack, metaspace).object(class_id)? as u32;
    // An implicit exception has no Java constructor frame. Initialize Throwable's
    // message, cause sentinel and lazy stack trace just as its constructor would.
    // 自动抛出的 StackOverflowError 和 OpenJDK 一样，getMessage() 返回 null。
    let message = match error {
        Throwable::Error(JvmError::StackOverflowError { .. }) => 0,
        _ => java::create_string_object(error.message(), stack, heap, metaspace)?,
    };
    let fields = &metaspace.classes[metaspace.class_id("java/lang/Throwable")].field_info;
    heap.put_field_u32(id, fields["detailMessage"].offset, message);
    heap.put_field_u32(id, fields["cause"].offset, id);
    crate::native::native_throwable::capture(id, stack, heap, metaspace, false)?;
    Ok(id)
}

fn handler(
    frame: &StackFrame,
    thrown: &str,
    metaspace: &Metaspace,
) -> Result<Option<usize>, Throwable> {
    let Some(code) = code(frame, metaspace) else {
        return Ok(None);
    };
    let class = &metaspace.classes[frame.class];
    for entry in &code.exception_table {
        if !(entry.start_pc as usize..entry.end_pc as usize).contains(&frame.instruction_pc) {
            continue;
        }
        // catch_type == 0 is the catch-all used for finally and synchronized blocks.
        if entry.catch_type != 0 {
            let name = class.class_name_at(entry.catch_type).ok_or_else(|| {
                JvmError::class_format(&frame.class_name, "Invalid catch type", None)
            })?;
            if name != thrown && !metaspace.is_subclass(thrown, name) {
                continue;
            }
        }
        return Ok(Some(entry.handler_pc as usize));
    }
    Ok(None)
}

pub fn dispatch(
    error: Throwable,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let mut id = match materialize(error, stack, heap, metaspace) {
        Err(Throwable::Error(JvmError::OutOfMemoryError { .. }))
            if heap.roots.world.emergency.get().is_some() =>
        {
            *heap.roots.world.emergency.get().unwrap()
        }
        result => result?,
    };
    while !stack.is_empty() {
        if let Some(callback) = stack.last_mut().unwrap().callback.take() {
            id = callback.wrap(id, stack, heap, metaspace)?;
        }
        let thrown = &metaspace.classes[heap.get_object_class_id(id as usize)? as usize].class_name;
        let frame = stack.last_mut().unwrap();
        if let Some(pc) = handler(frame, thrown, metaspace)? {
            // 异常进入处理器，不能再走原调用的正常返回入口。
            frame.jit_return = None;
            frame.op_stack.clear();
            frame.op_stack.push(StackFrameValue::Reference(id));
            frame.pc = pc;
            return Ok(());
        }
        stack.pop();
    }
    // A nested interpreter (e.g. <clinit>) may still have a caller.
    Err(Throwable::JavaObject(id))
}
