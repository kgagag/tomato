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
    match frame.op_stack.pop() {
        Some(Reference(id)) => Ok(id),
        _ => Err(Exception::null_pointer("Missing file argument").into()),
    }
}

fn path(id: u32, heap: &Heap, metaspace: &Metaspace) -> Result<String, Throwable> {
    // 不用替换字符修复非法路径，避免写到另一个同名文件。
    String::from_utf16(&java::string_units(id, heap, metaspace)?).map_err(|_| {
        Exception::io_error(IOErrorKind::InvalidInput, "Invalid file name", None).into()
    })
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
        metaspace.get_field_tupple(&class.class_name, &"fd".into(), "Ljava/io/FileDescriptor;")?;
    heap.get_field_ptr(stream, offset)
        .ok_or_else(|| Exception::null_pointer("FileDescriptor").into())
}

pub fn open(
    frame: &mut StackFrame,
    heap: &mut Heap,
    metaspace: &Metaspace,
    output: bool,
) -> Result<(), Throwable> {
    let append = output && frame.popi64() != 0;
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
    let len = frame.popi64() as i32;
    let off = frame.popi64() as i32;
    let id = pop_ref(frame)?;
    if !heap.is_array(id as usize) || heap.get_array_info(id) != (None, 8, 1) {
        return Err(Exception::IllegalArgumentException("Expected byte[]".into()).into());
    }
    if len < 0 || off < 0 || off > heap.get_array_length(id) as i32 - len {
        return Err(Exception::IndexOutOfBoundsException("Invalid byte range".into()).into());
    }
    Ok((id, off as usize..(off + len) as usize))
}

fn opened(heap: &mut Heap, id: u32) -> Result<&mut File, Throwable> {
    heap.files
        .get_mut(&id)
        .ok_or_else(|| Exception::io_error(IOErrorKind::Other, "Stream Closed", None).into())
}

// 在锁内复制句柄及 Java 参数，锁外执行系统调用，再把结果写回栈和堆。
pub(crate) struct BlockingIo(Box<dyn FnOnce() -> io::Result<IoResult> + Send>);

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
        frame.pause = Some(super::native_thread::Pause::Io(Self(Box::new(task))));
    }

    pub(crate) fn run(self) -> Result<IoResult, Throwable> {
        (self.0)().map_err(io_error)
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
        "available" => {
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
        "skip" => {
            let offset = frame.popi64();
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
            frame.op_stack.pop(); // append 已在打开文件时设置。
            let buf = if op == "write" {
                vec![frame.popi64() as u8]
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
