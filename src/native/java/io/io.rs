use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    ops::Range,
    path::Path,
};

use crate::{
    common::{
        error::{Exception, IOErrorKind, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Long, Null, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

pub(super) fn io_error(error: io::Error) -> Throwable {
    Exception::io_error(IOErrorKind::Other, error.to_string(), None).into()
}

pub(super) fn pop_ref(frame: &mut StackFrame) -> Result<u32, Throwable> {
    match frame.pop_reference()? {
        Reference(id) => Ok(id),
        _ => Err(Exception::null_pointer("Missing file argument").into()),
    }
}

pub(super) fn path(id: u32, heap: &Heap, metaspace: &Metaspace) -> Result<String, Throwable> {
    // 不用替换字符修复非法路径，避免写到另一个同名文件。
    String::from_utf16(&java::string_units(id, heap, metaspace)?).map_err(|_| {
        Exception::io_error(IOErrorKind::InvalidInput, "Invalid file name", None).into()
    })
}

pub fn canonicalize(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let name = path(pop_ref(frame)?, heap, space)?;
    if op == "canonicalizeWithPrefix0" {
        frame.pop_reference()?;
    }
    frame.pop_reference()?;
    // 解析已存在的路径和符号链接，允许末尾的目录或文件尚未创建。
    let mut full = std::path::PathBuf::new();
    for part in Path::new(&name).components() {
        match part {
            std::path::Component::ParentDir => {
                full.pop();
            }
            std::path::Component::CurDir => {}
            _ => {
                full.push(part);
                if full.is_symlink() {
                    full = fs::canonicalize(&full).map_err(io_error)?;
                }
            }
        }
    }
    let id = java::create_string_object(full.to_string_lossy().into_owned(), stack, heap, space)?;
    stack.last_mut().unwrap().op_stack.push(Reference(id));
    Ok(())
}

pub fn create_file_exclusively(
    frame: &mut StackFrame,
    heap: &Heap,
    metaspace: &Metaspace,
) -> Result<(), Throwable> {
    let name = path(pop_ref(frame)?, heap, metaspace)?;
    frame.pop_reference()?;
    let created = match OpenOptions::new().write(true).create_new(true).open(name) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
        Err(e) => return Err(io_error(e)),
    };
    frame.op_stack.push(Int(created as i32));
    Ok(())
}

fn file_path(file: u32, heap: &Heap, metaspace: &Metaspace) -> Result<String, Throwable> {
    let (_, field) = metaspace.resolve_field("java/io/File", "path", "Ljava/lang/String;")?;
    let id = heap
        .get_field_ptr(file, field.offset)
        .ok_or_else(|| Exception::null_pointer("File.path"))?;
    path(id, heap, metaspace)
}

pub fn rename(frame: &mut StackFrame, heap: &Heap, metaspace: &Metaspace) -> Result<(), Throwable> {
    let to = file_path(pop_ref(frame)?, heap, metaspace)?;
    let from = file_path(pop_ref(frame)?, heap, metaspace)?;
    frame.pop_reference()?; // FileSystem
    frame
        .op_stack
        .push(Int(fs::rename(from, to).is_ok() as i32));
    Ok(())
}

pub fn file_op(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let mode = if op == "checkAccess" {
        frame.pop_int()?
    } else {
        0
    };
    let time = if op == "setLastModifiedTime" {
        frame.pop_long()?
    } else {
        0
    };
    let file = pop_ref(frame)?;
    frame.pop_reference()?; // FileSystem
    let name = file_path(file, heap, metaspace)?;
    let path = Path::new(&name);
    let result = match op {
        "list" => {
            // 空目录返回空数组，非目录或读取失败返回 null。
            let names = fs::read_dir(path).and_then(|entries| {
                entries
                    .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
                    .collect()
            });
            match names {
                Ok(names) => Reference(java::string_array(names, stack, heap, metaspace)?),
                Err(_) => Null,
            }
        }
        "getBooleanAttributes" | "getBooleanAttributes0" => Int(path.metadata().map_or(0, |m| {
            let hidden = path
                .file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with('.'));
            1 | (m.is_file() as i32) << 1 | (m.is_dir() as i32) << 2 | (hidden as i32) << 3
        })),
        "getLastModifiedTime" => Long(
            path.metadata()
                .and_then(|m| m.modified())
                .map(millis)
                .unwrap_or(0),
        ),
        "setLastModifiedTime" => {
            let modified =
                std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_millis(time as u64));
            Int(
                modified.is_some_and(|t| File::open(path).and_then(|f| f.set_modified(t)).is_ok())
                    as i32,
            )
        }
        "getLength" => Long(path.metadata().map_or(0, |m| m.len() as i64)),
        "createDirectory" => Int(fs::create_dir(path).is_ok() as i32),
        "checkAccess" => Int(can_access(
            &name,
            match mode {
                4 => "READ",
                2 => "WRITE",
                1 => "EXECUTE",
                _ => "",
            },
        ) as i32),
        "delete0" => {
            let result = if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                fs::remove_dir(path)
            } else {
                fs::remove_file(path)
            };
            Int(result.is_ok() as i32)
        }
        _ => unreachable!(),
    };
    stack.last_mut().unwrap().op_stack.push(result);
    Ok(())
}

// 关闭标准流只影响当前虚拟机，不接管宿主机的原始文件描述符。
fn standard(id: u32, heap: &Heap, space: &Metaspace) -> Option<&'static str> {
    let fields = &space.classes[space.class_id("java/io/FileDescriptor")].field_info;
    if heap.get_field_i8(id, fields["closed"].offset) != 0 {
        return None;
    }
    ["in", "out", "err"]
        .into_iter()
        .find(|key| matches!(*fields[*key].value.lock().unwrap(), Reference(fd) if fd == id))
}

pub fn sync(frame: &mut StackFrame, heap: &Heap) -> Result<(), Throwable> {
    let id = pop_ref(frame)?;
    if heap
        .files
        .lock()
        .unwrap()
        .get(&id)
        .is_none_or(|file| file.sync_all().is_err())
    {
        return Err(Exception::SyncFailedException("Cannot sync file".into()).into());
    }
    Ok(())
}

// valid() 由 JDK 自己判断。仅写入 VM 的描述符编号，绝不暴露宿主机句柄。
pub(super) fn set_fd(heap: &mut Heap, space: &Metaspace, id: u32, open: bool) {
    let fields = &space.classes[space.class_id("java/io/FileDescriptor")].field_info;
    let value = if open { id as i32 } else { -1 };
    heap.put_field_i32(id, fields["fd"].offset, value);
    if let Some(field) = fields.get("handle") {
        heap.put_field_i64(id, field.offset, value.into());
    }
}

fn descriptor(
    frame: &mut StackFrame,
    heap: &Heap,
    metaspace: &Metaspace,
) -> Result<u32, Throwable> {
    let stream = pop_ref(frame)?;
    let class = &metaspace.classes[heap.get_object_class_id(stream as usize)? as usize];
    let (_, offset, ..) =
        metaspace.get_field_tuple(&class.class_name, "fd", "Ljava/io/FileDescriptor;")?;
    heap.get_field_ptr(stream, offset)
        .ok_or_else(|| Exception::null_pointer("FileDescriptor").into())
}

pub fn open(
    frame: &mut StackFrame,
    heap: &mut Heap,
    metaspace: &Metaspace,
    output: bool,
) -> Result<(), Throwable> {
    let append = output && frame.pop_int()? != 0;
    let name = path(pop_ref(frame)?, heap, metaspace)?;
    let fd = descriptor(frame, heap, metaspace)?;
    let mut options = OpenOptions::new();
    if output {
        options
            .write(true)
            .create(true)
            .append(append)
            .truncate(!append);
    } else {
        options.read(true);
    }
    let file = options
        .open(&name)
        .and_then(|file| {
            if file.metadata()?.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Is a directory",
                ));
            }
            Ok(file)
        })
        .map_err(|e| Exception::FileNotFoundException {
            path: name,
            message: e.to_string(),
        })?;
    heap.files.lock().unwrap().insert(fd, file);
    set_fd(heap, metaspace, fd, true);
    Ok(())
}

pub(super) fn byte_range(
    frame: &mut StackFrame,
    heap: &Heap,
) -> Result<(u32, Range<usize>), Throwable> {
    let len = frame.pop_int()?;
    let off = frame.pop_int()?;
    let id = pop_ref(frame)?;
    if !heap.is_array(id as usize) || heap.get_array_info(id) != (None, 8, 1) {
        return Err(Exception::IllegalArgumentException("Expected byte[]".into()).into());
    }
    if len < 0 || off < 0 || off > heap.get_array_length(id) as i32 - len {
        return Err(Exception::IndexOutOfBoundsException("Invalid byte range".into()).into());
    }
    Ok((id, off as usize..(off + len) as usize))
}

pub fn crc32(frame: &mut StackFrame, heap: &Heap, op: &str) -> Result<(), Throwable> {
    let bytes = if op == "update" {
        vec![frame.pop_int()? as u8]
    } else {
        let (id, range) = byte_range(frame, heap)?;
        heap.read_bytes(id, range)?
    };
    let mut crc = crc32fast::Hasher::new_with_initial(frame.pop_int()? as u32);
    crc.update(&bytes);
    frame.op_stack.push(Int(crc.finalize() as i32));
    Ok(())
}

fn opened(heap: &Heap, id: u32) -> Result<File, Throwable> {
    heap.files
        .lock()
        .unwrap()
        .get(&id)
        .ok_or_else(|| Exception::io_error(IOErrorKind::Other, "Stream Closed", None))?
        .try_clone()
        .map_err(io_error)
}

// 复制句柄及 Java 参数，进入安全点后执行系统调用，再把结果写回栈和堆。
pub(crate) struct BlockingIo(Box<dyn FnOnce() -> Result<IoResult, Throwable> + Send>);

impl std::fmt::Debug for BlockingIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BlockingIo")
    }
}

pub(crate) enum IoResult {
    Selected([u32; 3], [Vec<i32>; 3]),
    Connected(u32, socket2::Socket),
    Accepted(u32, u32, socket2::Socket),
    Datagram(u32, std::net::SocketAddr, i64, Vec<u8>),
    Addresses(u32, Vec<std::net::IpAddr>),
    Bytes(u32, usize, Vec<u8>),
    DirectBuffer(i64, Vec<u8>, i32),
    Vectors(Vec<(i64, Vec<u8>)>, i64),
    Byte(i32),
    Written,
}

impl BlockingIo {
    pub(super) fn defer(
        frame: &mut StackFrame,
        task: impl FnOnce() -> io::Result<IoResult> + Send + 'static,
    ) {
        Self::schedule(frame, move || task().map_err(io_error));
    }

    pub(super) fn defer_socket(
        frame: &mut StackFrame,
        task: impl FnOnce() -> io::Result<IoResult> + Send + 'static,
    ) {
        Self::schedule(frame, move || {
            task().map_err(|err| match err.kind() {
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
                    Exception::SocketTimeoutException(err.to_string()).into()
                }
                io::ErrorKind::ConnectionRefused => {
                    Exception::ConnectException(err.to_string()).into()
                }
                _ => io_error(err),
            })
        });
    }

    fn schedule(
        frame: &mut StackFrame,
        task: impl FnOnce() -> Result<IoResult, Throwable> + Send + 'static,
    ) {
        frame.pause = Some(super::native_thread::Pause::Io(Self(Box::new(task))));
    }

    pub(crate) fn run(self) -> Result<IoResult, Throwable> {
        (self.0)()
    }
}

impl IoResult {
    pub(super) fn read(mut stream: impl Read, dst: u32, range: Range<usize>) -> io::Result<Self> {
        let mut bytes = vec![0; range.len()];
        let count = stream.read(&mut bytes)?;
        bytes.truncate(count);
        Ok(Self::Bytes(dst, range.start, bytes))
    }

    pub(crate) fn apply(
        self,
        stack: &mut Vec<StackFrame>,
        heap: &mut Heap,
        space: &mut Metaspace,
    ) -> Result<(), Throwable> {
        let frame = stack.last_mut().unwrap();
        match self {
            Self::Selected(arrays, ready) => {
                let mut total = 0;
                for (id, list) in arrays.into_iter().zip(ready) {
                    total += list.len() as i32;
                    heap.put_basic_array_element(id, 0, list.len() as u64);
                    for (i, fd) in list.into_iter().enumerate() {
                        heap.put_basic_array_element(id, i + 1, fd as u64);
                    }
                }
                frame.op_stack.push(Int(total));
            }
            Self::Accepted(fd, addresses, socket) => {
                super::native_channel::accepted(stack, heap, space, fd, addresses, socket)?
            }
            Self::Datagram(id, peer, offset, bytes) => {
                let sender = super::native_channel::socket_address(stack, heap, space, peer)?;
                let class = &space.classes[space.class_id("sun/nio/ch/DatagramChannelImpl")];
                heap.put_field_reference(id, class.field_info["sender"].offset, sender);
                let count = bytes.len() as i32;
                Self::DirectBuffer(offset, bytes, count).apply(stack, heap, space)?;
            }
            Self::Connected(id, stream) => {
                super::native_socket::connected(stack, heap, space, id, stream)?
            }
            Self::Addresses(host, ips) => {
                super::native_socket::addresses(stack, heap, space, host, ips)?
            }
            Self::Bytes(dst, start, bytes) => {
                heap.write_bytes(dst, start, &bytes)?;
                frame.op_stack.push(Int(if bytes.is_empty() {
                    -1
                } else {
                    bytes.len() as i32
                }));
            }
            Self::DirectBuffer(offset, bytes, count) => {
                let mut buffers = heap.buffers.lock().unwrap();
                let dst = super::native_unsafe::buffer(&mut buffers, offset)?
                    .get_mut(..bytes.len())
                    .ok_or_else(|| {
                        Exception::IllegalArgumentException("Invalid NIO buffer".into())
                    })?;
                dst.copy_from_slice(&bytes);
                frame.op_stack.push(Int(count));
            }
            Self::Vectors(parts, count) => {
                // readv 可能只读满前几个缓冲区，未读到的区域保持原样。
                let mut remaining = count.max(0) as usize;
                let mut buffers = heap.buffers.lock().unwrap();
                for (offset, bytes) in parts {
                    if remaining == 0 {
                        break;
                    }
                    let n = remaining.min(bytes.len());
                    let dst = super::native_unsafe::buffer(&mut buffers, offset)?
                        .get_mut(..n)
                        .ok_or_else(|| {
                            Exception::IllegalArgumentException("Invalid NIO buffer".into())
                        })?;
                    dst.copy_from_slice(&bytes[..n]);
                    remaining -= n;
                }
                frame.op_stack.push(Long(count));
            }
            Self::Byte(value) => frame.op_stack.push(Int(value)),
            Self::Written => {}
        }
        Ok(())
    }
}

pub fn stream_op(
    frame: &mut StackFrame,
    heap: &mut Heap,
    metaspace: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    match op {
        "close0" => {
            let fd = descriptor(frame, heap, metaspace)?;
            heap.files.lock().unwrap().remove(&fd);
            set_fd(heap, metaspace, fd, false);
        }
        "available" | "available0" => {
            let fd = descriptor(frame, heap, metaspace)?;
            if standard(fd, heap, metaspace) == Some("in") {
                frame.op_stack.push(Int(0));
                return Ok(());
            }
            let mut file = opened(heap, fd)?;
            let len = file.metadata().map_err(io_error)?.len();
            let left = len.saturating_sub(file.stream_position().map_err(io_error)?);
            frame.op_stack.push(Int(left.min(i32::MAX as u64) as i32));
        }
        "skip" | "skip0" => {
            let offset = frame.pop_long()?;
            let fd = descriptor(frame, heap, metaspace)?;
            opened(heap, fd)?
                .seek(SeekFrom::Current(offset))
                .map_err(io_error)?;
            frame.op_stack.push(Long(offset));
        }
        "read0" | "readBytes" => {
            let destination = if op == "readBytes" {
                Some(byte_range(frame, heap)?)
            } else {
                None
            };
            let fd = descriptor(frame, heap, metaspace)?;
            if destination
                .as_ref()
                .is_some_and(|(_, range)| range.is_empty())
            {
                frame.op_stack.push(Int(0));
                return Ok(());
            }
            let mut input: Box<dyn Read + Send> = if standard(fd, heap, metaspace) == Some("in") {
                Box::new(io::stdin())
            } else {
                Box::new(opened(heap, fd)?)
            };
            BlockingIo::defer(frame, move || {
                if let Some((dst, range)) = destination {
                    IoResult::read(input, dst, range)
                } else {
                    let mut byte = [0u8];
                    let n = input.read(&mut byte)?;
                    Ok(IoResult::Byte(if n == 0 { -1 } else { byte[0] as i32 }))
                }
            });
        }
        "write" | "writeBytes" => {
            frame.pop_int()?; // append 已在打开文件时设置。
            let buf = if op == "write" {
                vec![frame.pop_int()? as u8]
            } else {
                let (id, range) = byte_range(frame, heap)?;
                heap.read_bytes(id, range)?
            };
            let fd = descriptor(frame, heap, metaspace)?;
            if !buf.is_empty() {
                let mut out: Box<dyn Write + Send> = match standard(fd, heap, metaspace) {
                    Some("out") => Box::new(io::stdout()),
                    Some("err") => Box::new(io::stderr()),
                    _ => Box::new(opened(heap, fd)?),
                };
                BlockingIo::defer(frame, move || {
                    out.write_all(&buf)?;
                    out.flush()?;
                    Ok(IoResult::Written)
                });
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

// 检查权限不打开目标，目录的写权限与能否作为文件打开是两回事。
#[cfg(unix)]
pub(super) fn can_access(path: &str, mode: &str) -> bool {
    use rustix::fs::{access, Access};
    let permission = match mode {
        "READ" => Access::READ_OK,
        "WRITE" => Access::WRITE_OK,
        "EXECUTE" => Access::EXEC_OK,
        _ => return false,
    };
    access(path, permission).is_ok()
}

#[cfg(not(unix))]
pub(super) fn can_access(path: &str, mode: &str) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    match mode {
        "READ" => metadata.is_dir() || File::open(path).is_ok(),
        "WRITE" => metadata.is_dir() || OpenOptions::new().write(true).open(path).is_ok(),
        _ => false,
    }
}
fn millis(time: std::time::SystemTime) -> i64 {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(e) => -(e.duration().as_millis() as i64),
    }
}

// Java 对象流使用大端序。写入时按 floatToIntBits / doubleToLongBits 规范统一 NaN。
pub(super) fn object_stream_floats(
    frame: &mut StackFrame,
    heap: &mut Heap,
    op: &str,
) -> Result<(), Throwable> {
    let count = frame.pop_int()? as usize;
    let dst_pos = frame.pop_int()? as usize;
    let dst = pop_ref(frame)?;
    let src_pos = frame.pop_int()? as usize;
    let src = pop_ref(frame)?;
    let writing = matches!(op, "floatsToBytes" | "doublesToBytes");
    let (values, start, bytes, offset) = if writing {
        (src, src_pos, dst, dst_pos)
    } else {
        (dst, dst_pos, src, src_pos)
    };
    let (atype, width) = if matches!(op, "floatsToBytes" | "bytesToFloats") {
        (6, 4)
    } else {
        (7, 8)
    };
    if !heap.is_array(values as usize)
        || heap.get_array_info(values) != (None, atype, 1)
        || !heap.is_array(bytes as usize)
        || heap.get_array_info(bytes) != (None, 8, 1)
    {
        return Err(
            Exception::IllegalArgumentException("Invalid object stream arrays".into()).into(),
        );
    }
    let size = heap.get_array_length(values) as usize;
    let capacity = heap.get_array_length(bytes) as usize;
    if start > size
        || count > size - start
        || offset > capacity
        || count > (capacity - offset) / width
    {
        return Err(
            Exception::IndexOutOfBoundsException("Invalid object stream range".into()).into(),
        );
    }
    for i in 0..count {
        let pos = offset + i * width;
        if writing {
            let bits = heap.get_basic_array_element(values, start + i).1.unwrap();
            let bits = match width {
                4 if f32::from_bits(bits as u32).is_nan() => 0x7fc00000,
                8 if f64::from_bits(bits).is_nan() => 0x7ff8000000000000,
                _ => bits,
            };
            for (j, &byte) in bits.to_be_bytes()[8 - width..].iter().enumerate() {
                heap.put_basic_array_element(bytes, pos + j, byte.into());
            }
        } else {
            let mut bits = 0;
            for j in 0..width {
                bits = (bits << 8) | heap.get_basic_array_element(bytes, pos + j).1.unwrap();
            }
            heap.put_basic_array_element(values, start + i, bits);
        }
    }
    Ok(())
}
