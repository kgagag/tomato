#[path = "windows_fs.rs"]
pub(super) mod windows_fs;

fn register_dir(heap: &Heap, entries: fs::ReadDir) -> i64 {
    let mut dirs = heap.nio_dirs.lock().unwrap();
    let mut handle = 1;
    while dirs.contains_key(&handle) {
        handle += 1;
    }
    dirs.insert(handle, entries);
    handle
}
// Java 8 Unix NIO。路径和缓冲区地址都在 Tomato 的虚拟地址空间内。
use super::{
    native_io::{can_access, io_error, pop_ref, set_fd, BlockingIo, IoResult},
    native_unsafe::buffer,
};
use crate::{
    classloader::class_loader::init_class,
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Long, Null, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, IoSlice, IoSliceMut, Read, Seek, SeekFrom, Write},
    time::{Duration, UNIX_EPOCH},
};

fn path(heap: &mut Heap, addr: i64) -> Result<String, Throwable> {
    let mut buffers = heap.buffers.lock().unwrap();
    let bytes = buffer(&mut buffers, addr)?;
    let len = bytes
        .iter()
        .position(|b| *b == 0)
        .ok_or_else(|| io_error(io::Error::other("Unterminated path")))?;
    String::from_utf8(bytes[..len].to_vec()).map_err(|_| io_error(io::Error::other("Invalid path")))
}

fn attributes(id: u32, m: fs::Metadata, heap: &mut Heap, space: &Metaspace) {
    let fields = &space.classes[space.class_id("sun/nio/fs/UnixFileAttributes")].field_info;
    heap.put_field_i64(id, fields["st_size"].offset, m.len() as i64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        for (name, val) in [
            ("st_mode", m.mode()),
            ("st_uid", m.uid()),
            ("st_gid", m.gid()),
            ("st_nlink", m.nlink() as u32),
        ] {
            heap.put_field_i32(id, fields[name].offset, val as i32);
        }
        for (name, val) in [
            ("st_ino", m.ino() as i64),
            ("st_dev", m.dev() as i64),
            ("st_atime_sec", m.atime()),
            ("st_atime_nsec", m.atime_nsec()),
            ("st_mtime_sec", m.mtime()),
            ("st_mtime_nsec", m.mtime_nsec()),
            ("st_ctime_sec", m.ctime()),
            ("st_ctime_nsec", m.ctime_nsec()),
        ] {
            heap.put_field_i64(id, fields[name].offset, val);
        }
    }
}

fn invalid() -> Throwable {
    Exception::IllegalArgumentException("Invalid NIO argument".into()).into()
}

fn push_bytes(
    stack: &mut [StackFrame],
    heap: &mut Heap,
    space: &Metaspace,
    bytes: &[u8],
) -> Result<(), Throwable> {
    let id = heap
        .alloc(stack, space)
        .basic_array(8, bytes.len() as u32, 1)? as u32;
    for (i, &byte) in bytes.iter().enumerate() {
        heap.put_basic_array_element(id, i, byte.into());
    }
    stack.last_mut().unwrap().op_stack.push(Reference(id));
    Ok(())
}

pub(super) fn unix(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let result: io::Result<()> = match op {
        "getcwd" | "strerror" => {
            let bytes = if op == "getcwd" {
                std::env::current_dir()
                    .map_err(io_error)?
                    .as_os_str()
                    .as_encoded_bytes()
                    .to_vec()
            } else {
                io::Error::from_raw_os_error(frame.pop_int()?)
                    .to_string()
                    .into_bytes()
            };
            push_bytes(stack, heap, space, &bytes)?;
            Ok(())
        }
        "opendir0" => {
            let name = path(heap, frame.pop_long()?)?;
            fs::read_dir(name).map(|dir| {
                frame.op_stack.push(Long(register_dir(heap, dir)));
            })
        }
        "readdir" => {
            let handle = frame.pop_long()?;
            // 只在取下一项时持锁，分配 Java 字节数组前先释放。
            let entry = heap
                .nio_dirs
                .lock()
                .unwrap()
                .get_mut(&handle)
                .ok_or_else(invalid)?
                .next();
            match entry {
                Some(Ok(entry)) => {
                    push_bytes(stack, heap, space, entry.file_name().as_encoded_bytes())?;
                    Ok(())
                }
                Some(Err(error)) => Err(error),
                None => {
                    frame.op_stack.push(Null);
                    Ok(())
                }
            }
        }
        "closedir" => {
            heap.nio_dirs
                .lock()
                .unwrap()
                .remove(&frame.pop_long()?)
                .ok_or_else(invalid)?;
            Ok(())
        }
        "mkdir0" => {
            let mode = frame.pop_int()?;
            let mut dir = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                dir.mode(mode as u32);
            }
            dir.create(path(heap, frame.pop_long()?)?)
        }
        "unlink0" => fs::remove_file(path(heap, frame.pop_long()?)?),
        "rmdir0" => fs::remove_dir(path(heap, frame.pop_long()?)?),
        "access0" => {
            let mode = frame.pop_int()?;
            let name = path(heap, frame.pop_long()?)?;
            if !std::path::Path::new(&name).exists() {
                Err(io::ErrorKind::NotFound.into())
            } else if [(1, "EXECUTE"), (2, "WRITE"), (4, "READ")]
                .iter()
                .all(|(n, m)| mode & n == 0 || can_access(&name, m))
            {
                Ok(())
            } else {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }
        "stat0" | "lstat0" | "fstat" => {
            let id = pop_ref(frame)?;
            let meta = match op {
                "fstat" => heap
                    .nio_files
                    .lock()
                    .unwrap()
                    .get(&frame.pop_int()?)
                    .ok_or_else(invalid)?
                    .metadata(),
                "stat0" => fs::metadata(path(heap, frame.pop_long()?)?),
                _ => fs::symlink_metadata(path(heap, frame.pop_long()?)?),
            };
            meta.map(|m| attributes(id, m, heap, space))
        }
        "open0" => {
            let mode = frame.pop_int()?;
            let flags = frame.pop_int()?;
            let name = path(heap, frame.pop_long()?)?;
            // 位值取自 Java 8 的 Linux UnixConstants，与运行 Rust 的系统无关。
            let mut options = OpenOptions::new();
            options
                .read(flags & 3 != 1)
                .write(flags & 3 != 0)
                .append(flags & 1024 != 0)
                .create(flags & 64 != 0)
                .create_new(flags & 192 == 192)
                .truncate(flags & 512 != 0);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(mode as u32);
                if flags & 131072 != 0 {
                    options.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
                }
            }
            #[cfg(not(unix))]
            if flags & 131072 != 0 {
                return Err(io_error(io::ErrorKind::Unsupported.into()));
            }
            options.open(name).map(|f| {
                let mut fd = 3;
                let mut files = heap.nio_files.lock().unwrap();
                while files.contains_key(&fd) {
                    fd += 1;
                }
                files.insert(fd, f);
                frame.op_stack.push(Int(fd));
            })
        }
        "close" => {
            heap.nio_files.lock().unwrap().remove(&frame.pop_int()?);
            Ok(())
        }
        "transfer" => {
            frame.pop_long()?;
            let src = frame.pop_int()?;
            let dst = frame.pop_int()?;
            let files = heap.nio_files.lock().unwrap();
            let mut input = files.get(&src).ok_or_else(invalid)?;
            let mut output = files.get(&dst).ok_or_else(invalid)?;
            io::copy(&mut input, &mut output).map(|_| ())
        }
        "fchmod" => {
            let mode = frame.pop_int()?;
            let files = heap.nio_files.lock().unwrap();
            let f = files.get(&frame.pop_int()?).ok_or_else(invalid)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                f.set_permissions(fs::Permissions::from_mode(mode as u32 & 0o777))
            }
            #[cfg(not(unix))]
            {
                Err(io::ErrorKind::Unsupported.into())
            }
        }
        "fchown" => {
            let gid = frame.pop_int()?;
            let uid = frame.pop_int()?;
            let files = heap.nio_files.lock().unwrap();
            let f = files.get(&frame.pop_int()?).ok_or_else(invalid)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                f.metadata().and_then(|m| {
                    if m.uid() == uid as u32 && m.gid() == gid as u32 {
                        Ok(())
                    } else {
                        Err(io::ErrorKind::PermissionDenied.into())
                    }
                })
            }
            #[cfg(not(unix))]
            {
                Err(io::ErrorKind::Unsupported.into())
            }
        }
        "utimes0" => {
            let time = |us: i64| {
                let d = Duration::from_micros(us.unsigned_abs());
                if us < 0 {
                    UNIX_EPOCH.checked_sub(d)
                } else {
                    UNIX_EPOCH.checked_add(d)
                }
                .ok_or_else(invalid)
            };
            let modified = time(frame.pop_long()?)?;
            let accessed = time(frame.pop_long()?)?;
            let name = path(heap, frame.pop_long()?)?;
            File::open(name).and_then(|f| {
                f.set_times(
                    fs::FileTimes::new()
                        .set_modified(modified)
                        .set_accessed(accessed),
                )
            })
        }
        _ => unreachable!(),
    };
    if let Err(e) = result {
        // 让 UnixException.translateToIOException 生成具体的 Java 文件异常。
        let errno = match e.kind() {
            io::ErrorKind::NotFound => 2,
            io::ErrorKind::AlreadyExists => 17,
            io::ErrorKind::PermissionDenied => 13,
            io::ErrorKind::DirectoryNotEmpty => 39,
            io::ErrorKind::NotADirectory => 20,
            #[cfg(unix)]
            _ if e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => 40,
            _ => e.raw_os_error().unwrap_or(5),
        };
        let class = init_class(&"sun/nio/fs/UnixException".into(), stack, heap, space)?.id;
        let id = heap.alloc(stack, space).object(class)? as u32;
        heap.put_field_i32(id, space.classes[class].field_info["errno"].offset, errno);
        return Err(Throwable::JavaObject(id));
    }
    Ok(())
}

pub(super) const IOV_MAX: usize = 1024;

// Java 8 的 IOVecWrapper 按 Unsafe.addressSize() 排列地址和长度。
// Tomato 两者都是 4 字节。阻塞期间只持有副本，不持有缓冲区锁或宿主指针。
fn vectors(
    heap: &Heap,
    address: i64,
    count: usize,
    read: bool,
) -> Result<Vec<(i64, Vec<u8>)>, Throwable> {
    if count > IOV_MAX {
        return Err(invalid());
    }
    let mut buffers = heap.buffers.lock().unwrap();
    let table = buffer(&mut buffers, address)?
        .get(..count * 8)
        .ok_or_else(invalid)?
        .to_vec();
    let mut parts = Vec::with_capacity(count);
    // 同一块直接内存可能在表里重复出现，限制一次系统调用的副本大小。
    let mut remaining = heap.capacity();
    for entry in table.chunks_exact(8) {
        if remaining == 0 {
            break;
        }
        let offset = i64::from(u32::from_ne_bytes(entry[..4].try_into().unwrap()));
        let len = u32::from_ne_bytes(entry[4..].try_into().unwrap()) as usize;
        if len == 0 {
            continue;
        }
        let src = buffer(&mut buffers, offset)?
            .get(..len)
            .ok_or_else(invalid)?;
        let n = len.min(remaining);
        parts.push((offset, if read { vec![0; n] } else { src[..n].to_vec() }));
        remaining -= n;
    }
    Ok(parts)
}

fn transfer_vectors(
    mut stream: impl Read + Write,
    mut parts: Vec<(i64, Vec<u8>)>,
    read: bool,
) -> io::Result<IoResult> {
    let result = if parts.is_empty() {
        Ok(0)
    } else if read {
        let mut slices: Vec<_> = parts.iter_mut().map(|(_, b)| IoSliceMut::new(b)).collect();
        stream.read_vectored(&mut slices)
    } else {
        let slices: Vec<_> = parts.iter().map(|(_, b)| IoSlice::new(b)).collect();
        stream.write_vectored(&slices)
    };
    let count = match result {
        Ok(0) if read && !parts.is_empty() => -1,
        Ok(n) => n as i64,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => -2,
        Err(e) if e.kind() == io::ErrorKind::Interrupted => -3,
        Err(e) => return Err(e),
    };
    Ok(IoResult::Vectors(
        if read { parts } else { Vec::new() },
        count,
    ))
}

pub(super) fn file(
    frame: &mut StackFrame,
    heap: &mut Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let position = if matches!(op, "pread0" | "pwrite0") {
        u64::try_from(frame.pop_long()?).map_err(|_| invalid())?
    } else {
        0
    };
    let vectored = matches!(op, "readv0" | "writev0");
    let len = if vectored || matches!(op, "read0" | "write0" | "pread0" | "pwrite0" | "force0") {
        usize::try_from(frame.pop_int()?).map_err(|_| invalid())?
    } else {
        0
    };
    let offset = if vectored
        || matches!(
            op,
            "read0" | "write0" | "pread0" | "pwrite0" | "seek0" | "truncate0"
        ) {
        frame.pop_long()?
    } else {
        0
    };
    let id = pop_ref(frame)?;
    let fd = heap.get_field_i32(
        id,
        space.classes[space.class_id("java/io/FileDescriptor")].field_info["fd"].offset,
    );
    {
        let mut channels = heap.channels.lock().unwrap();
        if let Some(socket) = channels.owned_socket(fd, id) {
            if op == "close0" {
                channels.close(fd);
                drop(channels);
                set_fd(heap, space, id, false);
                return Ok(());
            }
            drop(channels);
            if vectored {
                let read = op == "readv0";
                let parts = vectors(heap, offset, len, read)?;
                BlockingIo::defer_socket(frame, move || {
                    transfer_vectors(socket.as_ref(), parts, read)
                });
                return Ok(());
            }
            return super::native_channel::transfer(frame, heap, socket, op, offset, len);
        }
    }
    if op == "close0" {
        if heap.files.lock().unwrap().remove(&id).is_none() {
            heap.nio_files.lock().unwrap().remove(&fd);
        }
        set_fd(heap, space, id, false);
        return Ok(());
    }
    let files = heap.files.lock().unwrap();
    let nio = heap.nio_files.lock().unwrap();
    let file = files
        .get(&id)
        .or_else(|| nio.get(&fd))
        .ok_or_else(invalid)?;
    let value = match op {
        "size0" => Long(file.metadata().map_err(io_error)?.len() as i64),
        "seek0" => {
            let mut f = file;
            Long(
                if offset < 0 {
                    f.stream_position()
                } else {
                    f.seek(SeekFrom::Start(offset as u64))
                }
                .map_err(io_error)? as i64,
            )
        }
        "truncate0" => {
            file.set_len(u64::try_from(offset).map_err(|_| invalid())?)
                .map_err(io_error)?;
            Int(0)
        }
        "force0" => {
            file.sync_all().map_err(io_error)?;
            Int(0)
        }
        "readv0" | "writev0" => {
            let read = op == "readv0";
            let parts = vectors(heap, offset, len, read)?;
            let file = file.try_clone().map_err(io_error)?;
            BlockingIo::defer(frame, move || transfer_vectors(file, parts, read));
            return Ok(());
        }
        "read0" | "write0" | "pread0" | "pwrite0" => {
            let mut f = file.try_clone().map_err(io_error)?;
            let mut buffers = heap.buffers.lock().unwrap();
            let bytes = buffer(&mut buffers, offset)?
                .get(..len)
                .ok_or_else(invalid)?;
            let read = op.ends_with("read0");
            let positioned = op.starts_with('p');
            let mut bytes = if read { vec![0; len] } else { bytes.to_vec() };
            // 宿主机读写可能阻塞。只带走文件句柄和缓冲区副本。
            BlockingIo::defer(frame, move || {
                #[cfg(unix)]
                use std::os::unix::fs::FileExt;
                #[cfg(windows)]
                use std::os::windows::fs::FileExt;
                let n = match (read, positioned) {
                    #[cfg(unix)]
                    (true, true) => f.read_at(&mut bytes, position),
                    #[cfg(unix)]
                    (false, true) => f.write_at(&bytes, position),
                    #[cfg(windows)]
                    (true, true) => f.seek_read(&mut bytes, position),
                    #[cfg(windows)]
                    (false, true) => f.seek_write(&bytes, position),
                    (true, false) => f.read(&mut bytes),
                    (false, false) => f.write(&bytes),
                    #[cfg(not(any(unix, windows)))]
                    (_, true) => Err(io::ErrorKind::Unsupported.into()),
                }?;
                if read && n > 0 {
                    bytes.truncate(n);
                    Ok(IoResult::DirectBuffer(offset, bytes, n as i32))
                } else {
                    Ok(IoResult::Byte(if read && len != 0 { -1 } else { n as i32 }))
                }
            });
            return Ok(());
        }
        _ => unreachable!(),
    };
    frame.op_stack.push(value);
    Ok(())
}
