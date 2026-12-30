//! Java 8 WindowsDirectoryStream。Java 的 long 地址只指向 VM 管理的缓冲区。
use super::*;
use crate::utils::java::create_string_object;

fn directory(heap: &Heap, addr: i64) -> Result<String, Throwable> {
    let mut buffers = heap.buffers.lock().unwrap();
    let data = buffer(&mut buffers, addr)?;
    let mut units = Vec::new();
    for word in data.chunks_exact(2) {
        let c = u16::from_le_bytes([word[0], word[1]]);
        if c == 0 {
            if units.pop() != Some(b'*' as u16) {
                return Err(invalid());
            }
            let name = String::from_utf16(&units).map_err(|_| invalid())?;
            #[cfg(unix)]
            let name = name.replace('\\', "/");
            return Ok(name);
        }
        units.push(c);
    }
    Err(invalid())
}

// WIN32_FIND_DATAW 前 40 字节供 WindowsFileAttributes.fromFindData 读取。
fn find_data(entry: &fs::DirEntry) -> io::Result<[u8; 40]> {
    let m = entry.metadata()?;
    let mut data = [0; 40];
    #[cfg(windows)]
    let flags = std::os::windows::fs::MetadataExt::file_attributes(&m);
    #[cfg(unix)]
    let flags: u32 = if m.is_dir() { 16 } else { 128 };
    data[..4].copy_from_slice(&flags.to_le_bytes());
    for (i, t) in [m.created(), m.accessed(), m.modified()]
        .into_iter()
        .enumerate()
    {
        if let Some(d) = t.ok().and_then(|v| v.duration_since(UNIX_EPOCH).ok()) {
            let ticks = 116444736000000000 + (d.as_nanos() / 100) as u64;
            data[4 + i * 8..12 + i * 8].copy_from_slice(&ticks.to_le_bytes());
        }
    }
    data[28..32].copy_from_slice(&((m.len() >> 32) as u32).to_le_bytes());
    data[32..36].copy_from_slice(&(m.len() as u32).to_le_bytes());
    Ok(data)
}

pub(in crate::native) fn invoke(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    match op {
        "FindFirstFile0" => {
            let first = pop_ref(frame)?;
            let dir = directory(heap, frame.pop_long()?)?;
            let mut entries = fs::read_dir(dir).map_err(io_error)?;
            let mut name = 0;
            let mut attrs = 0;
            if let Some(entry) = entries.next().transpose().map_err(io_error)? {
                let data = find_data(&entry).map_err(io_error)?;
                attrs = i32::from_le_bytes(data[..4].try_into().unwrap());
                name = create_string_object(
                    entry.file_name().to_string_lossy().into_owned(),
                    stack,
                    heap,
                    space,
                )?;
            }
            let fields = &space.classes
                [space.class_id("sun/nio/fs/WindowsNativeDispatcher$FirstFile")]
            .field_info;
            heap.put_field_i64(first, fields["handle"].offset, register_dir(heap, entries));
            heap.put_field_reference(first, fields["name"].offset, name);
            heap.put_field_i32(first, fields["attributes"].offset, attrs);
        }
        "FindNextFile" => {
            let address = frame.pop_long()?;
            let handle = frame.pop_long()?;
            let entry = heap
                .nio_dirs
                .lock()
                .unwrap()
                .get_mut(&handle)
                .ok_or_else(invalid)?
                .next()
                .transpose()
                .map_err(io_error)?;
            let Some(entry) = entry else {
                frame.op_stack.push(Null);
                return Ok(());
            };
            let data = find_data(&entry).map_err(io_error)?;
            buffer(&mut heap.buffers.lock().unwrap(), address)?
                .get_mut(..data.len())
                .ok_or_else(invalid)?
                .copy_from_slice(&data);
            let name = create_string_object(
                entry.file_name().to_string_lossy().into_owned(),
                stack,
                heap,
                space,
            )?;
            stack.last_mut().unwrap().op_stack.push(Reference(name));
        }
        "FindClose" => {
            heap.nio_dirs.lock().unwrap().remove(&frame.pop_long()?);
        }
        _ => unreachable!(),
    }
    Ok(())
}
