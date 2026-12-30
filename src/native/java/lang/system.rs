use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::{
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{
        heap::{Heap, UNRESOLVED_COMPONENT},
        metaspace::Metaspace,
    },
    utils::java,
};

const NEWLINE: &str = if cfg!(windows) { "\r\n" } else { "\n" };

// Windows 版 Java 8 的系统种子源与 NIO 管道都向宿主请求随机字节。
pub(super) fn random_bytes(frame: &mut StackFrame, heap: &Heap) -> Result<(), Throwable> {
    let id = super::native_io::pop_ref(frame)?;
    let mut bytes = vec![0; heap.get_array_length(id) as usize];
    let ok = getrandom::fill(&mut bytes).is_ok();
    if ok {
        heap.write_bytes(id, 0, &bytes)?;
    }
    frame.op_stack.push(StackFrameValue::Int(ok as i32));
    Ok(())
}

pub fn init_properties(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    use crate::common::{stack_frame::push_stack_frame, value::StackFrameValue::Reference};
    let dir = std::env::current_dir().map_err(super::native_io::io_error)?;
    use crate::classloader::class_loader::{
        application_paths, boot_jars, bootstrap_jar, runtime_jar,
    };
    let rt = runtime_jar(&dir, "rt.jar");
    let home = rt.parent().unwrap_or(&dir);
    let jars = boot_jars(&dir);
    let windows = bootstrap_jar("java/io/WinNTFileSystem").is_some();
    let mac = bootstrap_jar("sun/nio/fs/MacOSXFileSystemProvider").is_some();
    let os = if windows {
        "Windows"
    } else if mac {
        "Mac OS X"
    } else {
        "Linux"
    };
    let mut tmp = std::env::temp_dir().to_string_lossy().into_owned();
    let mut user_dir = dir.to_string_lossy().into_owned();
    // 仓库自带的 WinNTFileSystem 将单个 / 开头的路径视作相对路径。
    if windows && cfg!(unix) && tmp.starts_with('/') {
        tmp.insert(0, '/');
    }
    if windows && cfg!(unix) && user_dir.starts_with('/') {
        user_dir.insert(0, '/');
    }
    let boot_path = std::env::join_paths(jars)
        .map_err(|e| Exception::IllegalArgumentException(e.to_string()))?;
    let app = std::env::join_paths(application_paths(&dir))
        .map_err(|e| Exception::IllegalArgumentException(e.to_string()))?;
    // 让 JDK 自己填充传入的 Properties。使用 Reader 保留路径中的非 ASCII 字符。
    let mut text = String::new();
    for (key, value) in [
        ("file.separator", std::path::MAIN_SEPARATOR_STR),
        ("path.separator", if cfg!(windows) { ";" } else { ":" }),
        ("line.separator", NEWLINE),
        ("user.dir", &user_dir),
        ("java.home", &home.to_string_lossy()),
        ("java.class.path", &app.to_string_lossy()),
        ("java.library.path", ""), // 只使用内建 Native，不搜索宿主机的 JNI 库。
        ("sun.boot.class.path", &boot_path.to_string_lossy()),
        // Java 8 的 Bits 在达到直接内存上限时会触发 GC，并协助处理待清理的引用。
        ("sun.nio.MaxDirectMemorySize", "-1"),
        // 保持 JDK 的 Native 反射路径，Tomato 不支持 HotSpot 特权访问器字节码。
        ("sun.reflect.inflationThreshold", "2147483647"),
        ("java.io.tmpdir", &tmp),
        ("java.vm.name", "Tomato"),
        ("java.specification.version", "1.8"),
        ("java.version", "1.8.0"),
        ("file.encoding", "UTF-8"),
        ("sun.jnu.encoding", "UTF-8"),
        ("user.language", "en"),
        ("user.country", "US"),
        ("java.awt.headless", "true"),
        ("os.name", os),
        ("os.version", if windows { "5.1" } else { "0" }),
        ("os.arch", std::env::consts::ARCH),
        ("sun.io.allowCriticalErrorMessageBox", "true"),
    ] {
        text.push_str(key);
        text.push('=');
        text.push_str(
            &value
                .replace('\\', "\\\\")
                .replace('\r', "\\r")
                .replace('\n', "\\n"),
        );
        text.push('\n');
    }
    let data = java::create_string_object(text, stack, heap, metaspace)?;
    let owner = "java/io/StringReader".to_owned();
    let class = crate::classloader::class_loader::init_class(&owner, stack, heap, metaspace)?.id;
    let reader = heap.alloc(stack, metaspace).object(class)? as u32;
    let load = metaspace
        .get_method_from_pool("java/util/Properties", "load", "(Ljava/io/Reader;)V")
        .ok_or_else(|| {
            JvmError::no_such_method("java/util/Properties", "load", "Missing JDK 8 method")
        })?;
    let ctor = metaspace
        .get_method_from_pool(&owner, "<init>", "(Ljava/lang/String;)V")
        .ok_or_else(|| JvmError::no_such_method(&owner, "<init>", "Missing JDK 8 method"))?;
    // 栈顶先构造 StringReader，再执行 load。原参数留在调用者栈上作返回值。
    let frame = stack.last_mut().unwrap();
    let props = frame.pop_reference()?;
    frame.op_stack.extend([props, props, Reference(reader)]);
    push_stack_frame(stack, load)?;
    stack
        .last_mut()
        .unwrap()
        .op_stack
        .extend([Reference(reader), Reference(data)]);
    push_stack_frame(stack, ctor)
}

// Unix 版 Java 8 按键、值交替读取 byte[][]。
pub fn environ(
    stack: &mut [StackFrame],
    heap: &mut Heap,
    space: &Metaspace,
) -> Result<(), Throwable> {
    let entries = std::env::vars_os()
        .flat_map(|(key, value)| [key, value])
        .collect::<Vec<_>>();
    let array = heap
        .alloc(stack, space)
        .reference_array(0, entries.len() as u32, 2, 8)? as u32;
    for (i, entry) in entries.iter().enumerate() {
        let bytes = entry.as_encoded_bytes();
        let id = heap
            .alloc(stack, space)
            .basic_array(8, bytes.len() as u32, 1)? as u32;
        for (index, &byte) in bytes.iter().enumerate() {
            heap.put_basic_array_element(id, index, byte.into());
        }
        heap.put_array_element(array, i, id.into());
    }
    stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Reference(array));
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
    stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Reference(id));
    Ok(())
}

// JDK 根据标识从 tzdb.dat 读取历史偏移和夏令时规则。
pub fn time_zone_id(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    stack.last_mut().unwrap().pop_reference()?; // java.home
    let zone = std::env::var("TZ")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let path = std::fs::read_link("/etc/localtime").ok()?;
            Some(path.to_str()?.split_once("/zoneinfo/")?.1.to_owned())
        })
        .unwrap_or_else(|| "UTC".into());
    let id = java::create_string_object(zone, stack, heap, space)?;
    stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Reference(id));
    Ok(())
}

// 两条执行路径共用完整校验，返回 true 代表无需逐个检查引用类型。
pub(crate) fn check_array_copy(
    heap: &Heap,
    src: u32,
    src_pos: i32,
    dst: u32,
    dst_pos: i32,
    len: i32,
) -> Result<bool, Throwable> {
    if src == 0 || dst == 0 {
        return Err(Exception::null_pointer("arraycopy on null").into());
    }
    let source = heap.get_array_info(src);
    let target = heap.get_array_info(dst);
    if source.2 == 0 || target.2 == 0 {
        return Err(Exception::ArrayStoreException("arraycopy requires arrays".into()).into());
    }

    // 多维数组的直接元素是引用，只有一维基本类型数组要求元素类型完全一致。
    let primitive = |(_, atype, depth)| (depth == 1 && atype != 12).then_some(atype);
    if primitive(source) != primitive(target) {
        return Err(Exception::ArrayStoreException("Incompatible array types".into()).into());
    }

    // 两端都检查完再开始写，避免 start + len 溢出或只复制一部分。
    for (id, start) in [(src, src_pos), (dst, dst_pos)] {
        let capacity = heap.get_array_length(id) as i32;
        if len < 0 || start < 0 || start > capacity - len {
            return Err(Exception::array_index_out_of_bounds(
                start,
                capacity,
                "Invalid arraycopy range",
            )
            .into());
        }
    }

    // 未加载的元素类共用占位符，需要比较两端的实际名称。
    if src != dst && source == target && source.0 == Some(UNRESOLVED_COMPONENT) {
        let names = heap.unresolved_components.lock().unwrap();
        return Ok(names
            .get(&src)
            .is_some_and(|name| Some(name) == names.get(&dst)));
    }
    Ok(src == dst || source == target)
}

pub fn array_copy(
    frame: &mut StackFrame,
    heap: &mut Heap,
    space: &Metaspace,
) -> Result<(), Throwable> {
    let len = frame.pop_int()?;
    let dst_pos = frame.pop_int()?;
    let dst = frame.pop_reference()?;
    let src_pos = frame.pop_int()?;
    let src = frame.pop_reference()?;

    let (StackFrameValue::Reference(src), StackFrameValue::Reference(dst)) = (src, dst) else {
        return Err(Exception::null_pointer("arraycopy on null").into());
    };
    if heap.try_copy_primitive(src, src_pos as u32, dst, dst_pos as u32, len as u32) {
        return Ok(());
    }
    if check_array_copy(heap, src, src_pos, dst, dst_pos, len)? {
        heap.copy_array(src, src_pos as usize, dst, dst_pos as usize, len as usize);
        return Ok(());
    }

    for i in 0..len {
        // 按顺序逐个检查。失败时，之前已经写入的前缀必须保留。
        let value = heap.get_reference_array_element(src, (src_pos + i) as usize);
        if let Some(id) = value {
            crate::interpreter::instructions::opcode_instanceof::check_store(
                dst, id as u32, heap, space,
            )?;
        }
        heap.put_reference_array_element(dst, (dst_pos + i) as usize, value.unwrap_or(0));
    }
    Ok(())
}

pub fn current_time_millis(
    vm_stack: &mut [StackFrame],
    _heap: &mut Heap,
    _metaspace: &mut Metaspace,
) {
    vm_stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Long(millis()));
}

pub(crate) extern "C" fn millis() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_millis() as i64,
        Err(error) => -(error.duration().as_millis() as i64),
    }
}

// join(timeout) 按已经过去的时间重新计算超时，不能受系统时钟校正影响。
pub fn nano_time(frame: &mut StackFrame) {
    frame.op_stack.push(StackFrameValue::Long(nanos()));
}

pub(crate) extern "C" fn nanos() -> i64 {
    static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

// RuntimeMXBean 的启动时间按墙上时钟记录，运行时长使用单调时钟。
pub(super) fn runtime_info(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    use StackFrameValue::{Int, Long, Reference};
    if op != "getVersion0" {
        stack.last_mut().unwrap().pop_reference()?;
    }
    let value = match op {
        "getVersion0" => Reference(java::create_string_object(
            "1.2".into(),
            stack,
            heap,
            space,
        )?),
        "getProcessId" => Int(std::process::id() as i32),
        "getStartupTime" => {
            let start = space
                .start_time
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            Long(start.as_millis() as i64)
        }
        "getUptime0" => Long(space.uptime.elapsed().as_millis() as i64),
        "getVmArguments0" => Reference(java::string_array(
            space.vm_options.clone(),
            stack,
            heap,
            space,
        )?),
        _ => unreachable!(),
    };
    stack.last_mut().unwrap().op_stack.push(value);
    Ok(())
}

// 内建库只使用 Tomato 已注册的 native，不加载宿主机的 JNI 动态库。
pub fn library(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let builtin = op == "load" && frame.pop_int()? != 0;
    let arg = frame.pop_reference()?;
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
        "findBuiltinLib" if name == mapped("zip") => "zip".into(),
        "findBuiltinLib" if name == mapped("nio") => "nio".into(),
        "findBuiltinLib" if name == mapped("awt") => "awt".into(),
        "findBuiltinLib" if name == mapped("management") => "management".into(),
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
            let (_, offset, ..) =
                space.get_field_tuple("java/lang/ClassLoader$NativeLibrary", "loaded", "Z")?;
            heap.put_field_i8(
                id,
                offset,
                (builtin && matches!(name.as_str(), "net" | "zip" | "awt" | "nio" | "management"))
                    as i8,
            );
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

// JDK 的 PerfCounter 通过 LongBuffer 读写计数，使用 VM 内的字节数组作为存储。
pub fn perf_counter(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let value = frame.pop_long()?;
    frame.pop_int()?;
    frame.pop_int()?;
    frame.pop_reference()?;
    frame.pop_reference()?;
    let bytes = heap.alloc(stack, space).basic_array(8, 8, 1)? as u32;
    for (i, byte) in value.to_ne_bytes().into_iter().enumerate() {
        heap.put_basic_array_element(bytes, i, byte.into());
    }
    let owner = "java/nio/ByteBuffer".to_owned();
    crate::classloader::class_loader::init_class(&owner, stack, heap, space)?;
    let wrap = space
        .get_method_from_pool(&owner, "wrap", "([B)Ljava/nio/ByteBuffer;")
        .ok_or_else(|| JvmError::no_such_method(&owner, "wrap", "Missing ByteBuffer.wrap"))?;
    stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(StackFrameValue::Reference(bytes));
    crate::common::stack_frame::push_stack_frame(stack, wrap)
}
