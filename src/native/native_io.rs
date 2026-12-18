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
        value::StackFrameValue::{Int, Long, Reference},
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
) -> Result<(), Throwable> {
    let name = path(pop_ref(stack.last_mut().unwrap())?, heap, space)?;
    // 解析已存在的路径和符号链接，允许末尾的目录或文件尚未创建。
    let mut full = std::path::PathBuf::new();
    for part in Path::new(&name).components() {
        match part {
            std::path::Component::ParentDir => { full.pop(); }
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
    let created = match OpenOptions::new().write(true).create_new(true).open(name) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
        Err(e) => return Err(io_error(e)),
    };
    frame.op_stack.push(Int(created as i32));
    Ok(())
}

pub fn file_op(
    frame: &mut StackFrame,
    heap: &Heap,
    metaspace: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let name = path(pop_ref(frame)?, heap, metaspace)?;
    let path = Path::new(&name);
    let result = match op {
        "getBooleanAttributes" => Int(path.metadata().map_or(0, |m| {
            // FileSystem.BA_EXISTS, BA_REGULAR, BA_DIRECTORY, BA_HIDDEN
            let hidden = path
                .file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with('.'));
            1 | (m.is_file() as i32) << 1 | (m.is_dir() as i32) << 2 | (hidden as i32) << 3
        })),
        "getLength" => Long(path.metadata().map_or(0, |m| m.len() as i64)),
        "mkdir0" => Int(fs::create_dir(path).is_ok() as i32),
        "canRead0" => Int(can_access(&name, "READ") as i32),
        "canWrite0" => Int(can_access(&name, "WRITE") as i32),
        "canExecute0" => Int(can_access(&name, "EXECUTE") as i32),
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
    frame.op_stack.push(result);
    Ok(())
}

// 关闭标准流只影响当前虚拟机，不接管宿主机的原始文件描述符。
fn standard(id: u32, heap: &Heap, space: &Metaspace) -> Option<&'static str> {
    let fields = &space.classes[space.class_map["java/io/FileDescriptor"]].field_info;
    if heap.get_field_i8(id, fields["closed"].offset) != 0 {
        return None;
    }
    ["in", "out", "err"]
        .into_iter()
        .find(|key| matches!(fields[*key].value, Reference(fd) if fd == id))
}

pub fn descriptor_op(
    frame: &mut StackFrame,
    heap: &Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let id = pop_ref(frame)?;
    let file = heap.files.get(&id);
    let ok = match op {
        "valid" => file.is_some() || standard(id, heap, space).is_some(),
        "sync0" => file.is_some_and(|file| file.sync_all().is_ok()),
        _ => unreachable!(),
    };
    frame.op_stack.push(Int(ok as i32));
    Ok(())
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
    heap.files.insert(fd, file);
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
        range.map(|i| heap.get_basic_array_element(id, i).1.unwrap() as u8).collect()
    };
    let mut crc = crc32fast::Hasher::new_with_initial(frame.pop_int()? as u32);
    crc.update(&bytes);
    frame.op_stack.push(Int(crc.finalize() as i32));
    Ok(())
}

fn opened(heap: &mut Heap, id: u32) -> Result<&mut File, Throwable> {
    heap.files
        .get_mut(&id)
        .ok_or_else(|| Exception::io_error(IOErrorKind::Other, "Stream Closed", None).into())
}

// 在锁内复制句柄及 Java 参数，锁外执行系统调用，再把结果写回栈和堆。
pub(crate) struct BlockingIo(Box<dyn FnOnce() -> Result<IoResult, Throwable> + Send>);

impl std::fmt::Debug for BlockingIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BlockingIo")
    }
}

pub(crate) enum IoResult {
    Connected(u32, std::net::TcpStream, u16),
    Bytes(u32, usize, Vec<u8>),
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

    pub(crate) fn apply(self, frame: &mut StackFrame, heap: &mut Heap) {
        match self {
            Self::Connected(id, stream, port) => {
                heap.sockets.insert(id, stream);
                frame.op_stack.push(Int(port.into()));
            }
            Self::Bytes(dst, start, bytes) => {
                for (i, &byte) in bytes.iter().enumerate() {
                    heap.put_array_element(dst, start + i, byte.into());
                }
                frame.op_stack.push(Int(if bytes.is_empty() {
                    -1
                } else {
                    bytes.len() as i32
                }));
            }
            Self::Byte(value) => frame.op_stack.push(Int(value)),
            Self::Written => {}
        }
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
            heap.files.remove(&fd);
        }
        "available" | "available0" => {
            let fd = descriptor(frame, heap, metaspace)?;
            if standard(fd, heap, metaspace) == Some("in") {
                frame.op_stack.push(Int(0));
                return Ok(());
            }
            let file = opened(heap, fd)?;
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
                Box::new(opened(heap, fd)?.try_clone().map_err(io_error)?)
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
                range
                    .map(|i| heap.get_basic_array_element(id, i).1.unwrap() as u8)
                    .collect()
            };
            let fd = descriptor(frame, heap, metaspace)?;
            if !buf.is_empty() {
                let mut out: Box<dyn Write + Send> = match standard(fd, heap, metaspace) {
                    Some("out") => Box::new(io::stdout()),
                    Some("err") => Box::new(io::stderr()),
                    _ => Box::new(opened(heap, fd)?.try_clone().map_err(io_error)?),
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

pub fn file_channel(
    frame: &mut StackFrame,
    heap: &mut Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    if op == "open0" {
        let truncate = frame.pop_int()? != 0;
        let exclusive = frame.pop_int()? != 0;
        let create = frame.pop_int()? != 0;
        let append = frame.pop_int()? != 0;
        let write = frame.pop_int()? != 0;
        let read = frame.pop_int()? != 0;
        let name = path(pop_ref(frame)?, heap, space)?;
        let fd = pop_ref(frame)?;
        let opened = OpenOptions::new().read(read).write(write).append(append)
            .create(create).create_new(exclusive).truncate(truncate).open(name);
        let result = match opened {
            Ok(file) => {
                if file.metadata().map_err(io_error)?.is_dir() {
                    return Err(io_error(io::Error::other("Is a directory")));
                }
                heap.files.insert(fd, file);
                0
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => 1,
            Err(e) if e.kind() == io::ErrorKind::NotFound => 2,
            Err(e) => return Err(io_error(e)),
        };
        frame.op_stack.push(Int(result));
        return Ok(());
    }
    let offset = if matches!(op, "seek0" | "truncate0") { frame.pop_long()? as u64 } else { 0 };
    let fd = descriptor(frame, heap, space)?;
    let file = opened(heap, fd)?;
    match op {
        "position0" => frame.op_stack.push(Long(file.stream_position().map_err(io_error)? as i64)),
        "size0" => frame.op_stack.push(Long(file.metadata().map_err(io_error)?.len() as i64)),
        "seek0" => { file.seek(SeekFrom::Start(offset)).map_err(io_error)?; }
        "truncate0" => file.set_len(offset).map_err(io_error)?,
        _ => unreachable!(),
    }
    Ok(())
}

fn millis(time: std::time::SystemTime) -> i64 {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(e) => -(e.duration().as_millis() as i64),
    }
}

pub fn attributes(
    stack: &mut [StackFrame],
    heap: &mut Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    if op == "setTimes0" {
        let accessed = frame.pop_long()?;
        let modified = frame.pop_long()?;
        let name = path(pop_ref(frame)?, heap, space)?;
        let time = |ms: i64| {
            let delta = std::time::Duration::from_millis(ms.unsigned_abs());
            let epoch = std::time::UNIX_EPOCH;
            if ms < 0 { epoch.checked_sub(delta) } else { epoch.checked_add(delta) }
                .ok_or_else(|| io_error(io::Error::other("Invalid file time")))
        };
        let mut times = fs::FileTimes::new();
        if modified != i64::MIN { times = times.set_modified(time(modified)?); }
        if accessed != i64::MIN { times = times.set_accessed(time(accessed)?); }
        #[cfg(windows)]
        let file = OpenOptions::new().write(true).open(name);
        #[cfg(not(windows))]
        let file = File::open(name);
        return file.and_then(|f| f.set_times(times)).map_err(io_error);
    }
    let follow = frame.pop_int()? != 0;
    let name = path(pop_ref(frame)?, heap, space)?;
    let metadata = if follow { fs::metadata(name) } else { fs::symlink_metadata(name) };
    let m = match metadata {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            frame.op_stack.push(crate::common::value::StackFrameValue::Null);
            return Ok(());
        }
        Err(e) => return Err(io_error(e)),
    };
    let kind = if m.is_file() { 1 } else if m.is_dir() { 2 } else if m.is_symlink() { 3 } else { 0 };
    let modified = millis(m.modified().map_err(io_error)?);
    let values = [kind, m.len() as i64, modified, m.accessed().map(millis).unwrap_or(modified),
                  m.created().map(millis).unwrap_or(modified)];
    let id = heap.alloc(stack, space).basic_array(11, values.len() as u32, 1)? as u32;
    for (i, v) in values.into_iter().enumerate() {
        heap.put_basic_array_element(id, i, v as u64);
    }
    stack.last_mut().unwrap().op_stack.push(Reference(id));
    Ok(())
}

pub fn file_check(
    frame: &mut StackFrame,
    heap: &Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let arg = path(pop_ref(frame)?, heap, space)?;
    let name = path(pop_ref(frame)?, heap, space)?;
    let ok = if op == "sameFile0" {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let a = fs::metadata(name).map_err(io_error)?;
            let b = fs::metadata(arg).map_err(io_error)?;
            a.dev() == b.dev() && a.ino() == b.ino()
        }
        #[cfg(not(unix))]
        { fs::canonicalize(name).map_err(io_error)? == fs::canonicalize(arg).map_err(io_error)? }
    } else {
        can_access(&name, &arg)
    };
    frame.op_stack.push(Int(ok as i32));
    Ok(())
}

// 检查权限不打开目标，目录的写权限与能否作为文件打开是两回事。
#[cfg(unix)]
fn can_access(path: &str, mode: &str) -> bool {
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
fn can_access(path: &str, mode: &str) -> bool {
    let Ok(metadata) = fs::metadata(path) else { return false };
    match mode {
        "READ" => metadata.is_dir() || File::open(path).is_ok(),
        "WRITE" => metadata.is_dir() || OpenOptions::new().write(true).open(path).is_ok(),
        _ => false,
    }
}
