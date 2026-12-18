use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::{
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::{as_i32, StackFrameValue},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

const NEWLINE: &str = if cfg!(windows) { "\r\n" } else { "\n" };

pub fn init_properties(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let owner = "java/lang/TomatoProperties".to_owned();
    crate::classloader::class_loader::init_class(&owner, stack, heap, metaspace)?;
    let props = metaspace.get_field_value_from_root(&owner, &"defaults".into())?;
    let system = "java/lang/System".to_owned();
    metaspace.put_field_value_to_root(&system, &"props".into(), props)?;
    let line = java::create_string_object(NEWLINE.into(), stack, heap, metaspace)?;
    metaspace.put_field_value_to_root(&system, &"lineSeparator".into(), StackFrameValue::Reference(line))?;
    // JDK 8 反射通过 SharedSecrets 访问声明类的常量池。
    let setup = metaspace
        .get_method_from_pool(&system, &"setJavaLangAccess".into(), &"()V".into())
        .ok_or_else(|| JvmError::no_such_method(&system, "setJavaLangAccess", "Missing JDK 8 setup"))?;
    crate::common::stack_frame::push_stack_frame(stack, setup)
}

// Unix 版 Java 8 按键、值交替读取 byte[][]。
pub fn environ(frame: &mut StackFrame, heap: &mut Heap) -> Result<(), Throwable> {
    let entries = std::env::vars_os().flat_map(|(key, value)| [key, value]).collect::<Vec<_>>();
    let array = heap.create_reference_array(0, entries.len() as u32, 2, 8)? as u32;
    for (i, entry) in entries.iter().enumerate() {
        let bytes = entry.as_encoded_bytes();
        let id = heap.create_basic_array(8, bytes.len() as u32, 1)? as u32;
        for (index, &byte) in bytes.iter().enumerate() {
            heap.put_basic_array_element(id, index, byte.into());
        }
        heap.put_array_element(array, i, id.into());
    }
    frame.op_stack.push(StackFrameValue::Reference(array));
    Ok(())
}

// 随项目提供的 Windows 版 rt.jar 使用 NUL 分隔的环境块。
pub fn environment_block(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let mut block = String::new();
    for (key, value) in std::env::vars_os() {
        block.push_str(&key.to_string_lossy());
        block.push('=');
        block.push_str(&value.to_string_lossy());
        block.push('\0');
    }
    block.push('\0');
    let id = java::create_string_object(block, stack, heap, space)?;
    stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(id));
    Ok(())
}

// JDK 根据标识从 tzdb.dat 读取历史偏移和夏令时规则。
pub fn time_zone_id(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    stack.last_mut().unwrap().op_stack.pop(); // java.home
    let zone = std::env::var("TZ").ok().filter(|s| !s.is_empty()).or_else(|| {
        let path = std::fs::read_link("/etc/localtime").ok()?;
        Some(path.to_str()?.split_once("/zoneinfo/")?.1.to_owned())
    }).unwrap_or_else(|| "UTC".into());
    let id = java::create_string_object(zone, stack, heap, space)?;
    stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(id));
    Ok(())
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
        "java.home" => {
            let dir = std::env::current_dir().map_err(super::native_io::io_error)?;
            let path = crate::classloader::class_loader::runtime_jar(&dir, "rt.jar");
            path.parent().unwrap_or(&dir).to_string_lossy().into_owned()
        }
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

pub fn current_time_millis(vm_stack: &mut Vec<StackFrame>, _heap: &mut Heap, _metaspace: &mut Metaspace) {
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

// join(timeout) 按已经过去的时间重新计算超时，不能受系统时钟校正影响。
pub fn nano_time(frame: &mut StackFrame) {
    static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let elapsed = ORIGIN.get_or_init(Instant::now).elapsed();
    frame.op_stack.push(StackFrameValue::Long(elapsed.as_nanos() as i64));
}

// 内建库只使用 Tomato 已注册的 native，不加载宿主机的 JNI 动态库。
pub fn library(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let builtin = op == "load" && frame.popi64() != 0;
    let arg = frame.op_stack.pop().unwrap();
    let name = java::convert_to_rust_string(arg, stack, heap, space)?;
    let mapped = |s: &str| {
        format!(
            "{}{}{}",
            std::env::consts::DLL_PREFIX,
            s,
            std::env::consts::DLL_SUFFIX
        )
    };
    let result = match op {
        "mapLibraryName" => mapped(&name),
        "findBuiltinLib" if name == mapped("net") => "net".into(),
        "findBuiltinLib" => {
            stack
                .last_mut()
                .unwrap()
                .op_stack
                .push(StackFrameValue::Null);
            return Ok(());
        }
        "load" => {
            let id = super::native_io::pop_ref(stack.last_mut().unwrap())?;
            let (_, offset, ..) = space.get_field_tupple(
                &"java/lang/ClassLoader$NativeLibrary".into(),
                &"loaded".into(),
                "Z",
            )?;
            heap.put_field_i8(id, offset, (builtin && name == "net") as i8);
            return Ok(());
        }
        _ => unreachable!(),
    };
    let id = java::create_string_object(result, stack, heap, space)?;
    stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Reference(id));
    Ok(())
}
