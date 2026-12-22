use crate::{
    classfile::class::AttributeInfo,
    classloader::class_loader::init_class,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

fn offset(space: &Metaspace) -> u32 {
    space.classes[space.class_id("java/lang/Throwable")].field_info["backtrace"].offset
}

// 类与方法表在 VM 生命周期内稳定。每帧只存 class ID、方法表下标和调用点 pc，
// 等 Java 端实际请求堆栈时才创建 StackTraceElement。
pub fn capture(
    id: u32,
    stack: &[StackFrame],
    heap: &mut Heap,
    space: &Metaspace,
    explicit: bool,
) -> Result<(), Throwable> {
    // VM 直接创建的异常（包括反射包装异常）没有执行 Throwable 构造器。
    if !explicit {
        let fields = &space.classes[space.class_id("java/lang/Throwable")].field_info;
        for (field, sentinel) in [
            ("stackTrace", "UNASSIGNED_STACK"),
            ("suppressedExceptions", "SUPPRESSED_SENTINEL"),
        ] {
            if let Reference(value) = *fields[sentinel].value.lock().unwrap() {
                heap.put_field_u32(id, fields[field].offset, value);
            }
        }
    }
    let mut frames = stack.iter().rev().peekable();
    if explicit {
        frames.next(); // Throwable.fillInStackTrace()
        while frames
            .peek()
            .is_some_and(|f| f.method_name == "<init>" && f.local.first() == Some(&Reference(id)))
        {
            frames.next();
        }
    }
    let data = heap
        .alloc(stack, space)
        .basic_array(11, frames.len() as u32, 1)? as u32;
    for (i, frame) in frames.enumerate() {
        let class = &space.classes[frame.class];
        let method = class
            .method_info
            .iter()
            .position(|m| m.method_name == frame.method_name && m.descriptor == frame.descriptor)
            .ok_or_else(|| {
                JvmError::class_format(&class.class_name, "Missing stack frame method", None)
            })?;
        let entry =
            ((frame.class as u64) << 32) | ((method as u64) << 16) | frame.instruction_pc as u64;
        heap.put_array_element(data, i, entry);
    }
    heap.put_field_reference(id, offset(space), data);
    Ok(())
}

pub fn fill_in_stack_trace(
    stack: &mut [StackFrame],
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    frame.pop_int()?; // dummy，this 留作返回值
    let Some(&Reference(id)) = frame.op_stack.last() else {
        return Err(Exception::null_pointer("Throwable.fillInStackTrace").into());
    };
    capture(id, stack, heap, space, true)
}

pub fn trace(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let index = if op == "getStackTraceElement" {
        Some(frame.pop_int()? as usize)
    } else {
        None
    };
    let Reference(id) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("Throwable").into());
    };
    let data = heap.get_field_ptr(id, offset(space));
    let depth = data.map_or(0, |a| heap.get_array_length(a));
    let Some(index) = index else {
        frame.op_stack.push(Int(depth as i32));
        return Ok(());
    };
    if index >= depth as usize {
        return Err(Exception::IndexOutOfBoundsException("Stack trace index".into()).into());
    }
    let bits = heap.get_array_element(data.unwrap(), index).1.unwrap();
    let class = &space.classes[(bits >> 32) as usize];
    let method = &class.method_info[((bits >> 16) & 0xffff) as usize];
    let source = class.attribute_info.iter().find_map(|attr| match attr {
        AttributeInfo::SourceFile(file) => Some(file.clone()),
        _ => None,
    });
    let line = method
        .attributes
        .iter()
        .find_map(|attr| match attr {
            AttributeInfo::Code(code) => code
                .line_numbers
                .iter()
                .rev()
                .find(|(pc, _)| *pc <= bits as u16)
                .map(|&(_, line)| line as i32),
            _ => None,
        })
        .unwrap_or(-1);
    let name = class.class_name.replace('/', ".");
    let method = method.method_name.clone();
    let class_name = java::create_string_object(name, stack, heap, space)?;
    let method_name = java::create_string_object(method, stack, heap, space)?;
    let file_name = source
        .map(|file| java::create_string_object(file, stack, heap, space))
        .transpose()?;
    let element_name = "java/lang/StackTraceElement".to_owned();
    let element = init_class(&element_name, stack, heap, space)?.id;
    let object = heap.alloc(stack, space).object(element)? as u32;
    let fields = &space.classes[element].field_info;
    heap.put_field_reference(object, fields["declaringClass"].offset, class_name);
    heap.put_field_reference(object, fields["methodName"].offset, method_name);
    if let Some(file) = file_name {
        heap.put_field_reference(object, fields["fileName"].offset, file);
    }
    heap.put_field_i32(object, fields["lineNumber"].offset, line);
    stack.last_mut().unwrap().op_stack.push(Reference(object));
    Ok(())
}
