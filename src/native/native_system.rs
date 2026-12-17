use std::time::{Instant, SystemTime, UNIX_EPOCH};

use log::info;

use crate::{
    classfile::class::MethodInfo,
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::{as_i32, StackFrameValue},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

extern crate env_logger;
extern crate log;

const NEWLINE: &str = if cfg!(windows) { "\r\n" } else { "\n" };

pub fn init_properties(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let owner = "java/lang/TomatoProperties".to_owned();
    crate::classloader::class_loader::find_class(&owner, stack, heap, metaspace)?;
    let props = metaspace.get_field_value_from_root(&owner, &"defaults".into())?;
    let system = "java/lang/System".to_owned();
    metaspace.put_field_value_to_root(&system, &"props".into(), props)?;
    let line = java::create_string_object(NEWLINE.into(), stack, heap, metaspace)?;
    metaspace.put_field_value_to_root(&system, &"lineSeparator".into(), StackFrameValue::Reference(line))
}

pub fn property(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let arg = stack.last_mut().unwrap().op_stack.pop().unwrap();
    let key = java::convert_to_rust_string(arg, stack, heap, metaspace)?;
    let value = match key.as_str() {
        "file.separator" => std::path::MAIN_SEPARATOR.to_string(),
        "path.separator" => if cfg!(windows) { ";" } else { ":" }.to_owned(),
        "line.separator" => NEWLINE.to_owned(),
        "user.dir" => std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned(),
        "java.io.tmpdir" => std::env::temp_dir().to_string_lossy().into_owned(),
        _ => return Err(Exception::IllegalArgumentException(key).into()),
    };
    let id = java::create_string_object(value, stack, heap, metaspace)?;
    stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(id));
    Ok(())
}

pub fn array_copy(frame: &mut StackFrame, heap: &mut Heap, space: &Metaspace) -> Result<(), Throwable> {
    let len = as_i32(&frame.op_stack.pop().unwrap())?;
    let dst_pos = as_i32(&frame.op_stack.pop().unwrap())?;
    let dst = frame.op_stack.pop().unwrap();
    let src_pos = as_i32(&frame.op_stack.pop().unwrap())?;
    let src = frame.op_stack.pop().unwrap();

    let (StackFrameValue::Reference(src), StackFrameValue::Reference(dst)) = (src, dst) else {
        return Err(Exception::null_pointer("arraycopy on null").into());
    };
    if !heap.is_array(src as usize) || !heap.is_array(dst as usize) {
        return Err(Exception::ArrayStoreException("arraycopy requires arrays".into()).into());
    }

    // 多维数组的直接元素是引用，只有一维基本类型数组要求元素类型完全一致。
    let primitive = |id| {
        let (_, atype, depth) = heap.get_array_info(id);
        (depth == 1 && atype != 12).then_some(atype)
    };
    if primitive(src) != primitive(dst) {
        return Err(Exception::ArrayStoreException("Incompatible array types".into()).into());
    }

    // 两端都检查完再开始写，避免 start + len 溢出或只复制一部分。
    for (id, start) in [(src, src_pos), (dst, dst_pos)] {
        let capacity = heap.get_array_length(id) as i32;
        if len < 0 || start < 0 || start > capacity - len {
            return Err(Exception::array_index_out_of_bounds(
                start, capacity, "Invalid arraycopy range",
            ).into());
        }
    }

    let check = src != dst && primitive(dst).is_none();
    let backwards = src == dst && src_pos < dst_pos && dst_pos - src_pos < len;
    for i in 0..len {
        let offset = if backwards { len - 1 - i } else { i };
        let (_, value) = heap.get_array_element(src, (src_pos + offset) as usize);
        // 按顺序逐个检查。失败时，之前已经写入的前缀必须保留。
        if check {
            if let Some(id) = value.filter(|&v| v != 0) {
                crate::interpreter::instructions::opcode_instanceof::check_store(dst, id as u32, heap, space)?;
            }
        }
        heap.put_array_element(dst, (dst_pos + offset) as usize, value.unwrap_or(0));
    }
    Ok(())
}

pub fn current_time_millis(vm_stack: &mut Vec<StackFrame>, heap: &mut Heap, metaspace: &mut Metaspace) {
    let frame_index = vm_stack.len() - 1;
    let frame = &mut vm_stack[frame_index];
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(n) => {
            frame
                .op_stack
                .push(StackFrameValue::Long(n.as_millis() as i64));
        }
        Err(_) => panic!("系统时间设置在了UNIX纪元之前！"),
    }
}

pub fn nano_time(vm_stack: &mut Vec<StackFrame>, heap: &mut Heap, metaspace: &mut Metaspace) {
    let frame_index = vm_stack.len() - 1;
    let frame = &mut vm_stack[frame_index];
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(n) => {
            frame
                .op_stack
                .push(StackFrameValue::Long(n.as_nanos() as i64));
        }
        Err(_) => panic!("系统时间设置在了UNIX纪元之前！"),
    }
}
