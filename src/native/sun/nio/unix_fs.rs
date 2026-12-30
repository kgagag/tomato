//! UnixNativeDispatcher 使用 Java 8 的 Linux 标志值，路径来自 VM 虚拟地址空间。
use super::*;
use crate::{classloader::class_loader::init_class, native::native_io::can_access};
use std::{
    fs::{File, OpenOptions},
    time::Duration,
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

pub(in crate::native) fn invoke(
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
            crate::os::create_dir(path(heap, frame.pop_long()?)?, mode as u32)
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
            {
                let _ = mode;
                if flags & 131072 != 0 {
                    return Err(io_error(io::ErrorKind::Unsupported.into()));
                }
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
                let _ = (mode, f);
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
                let _ = (gid, uid, f);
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
