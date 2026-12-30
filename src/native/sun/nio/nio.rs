//! FileDispatcherImpl 和 SocketDispatcher 共用直接缓冲区及散布、聚集读写。
#[path = "unix_fs.rs"]
pub(super) mod unix_fs;
#[path = "windows_fs.rs"]
pub(super) mod windows_fs;

use super::{
    native_io::{io_error, pop_ref, set_fd, BlockingIo, IoResult},
    native_unsafe::buffer,
};
use crate::{
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Long, Null, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};
use std::{
    fs,
    io::{self, IoSlice, IoSliceMut, Read, Seek, SeekFrom, Write},
    time::UNIX_EPOCH,
};

fn register_dir(heap: &Heap, entries: fs::ReadDir) -> i64 {
    let mut dirs = heap.nio_dirs.lock().unwrap();
    let mut handle = 1;
    while dirs.contains_key(&handle) {
        handle += 1;
    }
    dirs.insert(handle, entries);
    handle
}

fn invalid() -> Throwable {
    Exception::IllegalArgumentException("Invalid NIO argument".into()).into()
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
            "read0" | "write0" | "pread0" | "pwrite0" | "seek0" | "position0" | "truncate0"
        ) {
        frame.pop_long()?
    } else {
        0
    };
    let id = pop_ref(frame)?;
    if op == "position0" {
        pop_ref(frame)?; // Windows JDK 8 的 FileChannelImpl.position0 是实例方法。
    }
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
        "seek0" | "position0" => {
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
