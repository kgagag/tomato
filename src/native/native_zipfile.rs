// ZipFile 读取压缩后的原始字节，解压由 JDK 的 InflaterInputStream 负责。
// jzfile 是对象 ID，jzentry 的高 32 位是 ID，低 32 位是条目索引。没有宿主机指针。
use super::native_io::{byte_range, io_error, pop_ref};
use crate::classloader::zip_reader::ZipReader;
use crate::{
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{self, Int, Long, Null, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};
use zip::ZipArchive;

pub(crate) struct Archive {
    zip: ZipArchive<ZipReader>,
    raw: File,
}

fn invalid() -> Throwable {
    io_error(io::Error::other("Invalid ZIP handle"))
}

fn array(
    stack: &[StackFrame],
    heap: &mut Heap,
    space: &Metaspace,
    data: &[u8],
) -> Result<StackFrameValue, Throwable> {
    if data.is_empty() {
        return Ok(Null);
    }
    let id = heap
        .alloc(stack, space)
        .basic_array(8, data.len() as u32, 1)? as u32;
    for (i, b) in data.iter().enumerate() {
        heap.put_basic_array_element(id, i, (*b).into());
    }
    Ok(Reference(id))
}

pub(super) fn run(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
    desc: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let result = match op {
        "initIDs" => return Ok(()),
        "open" => {
            frame.pop_int()?; // usemmap
            frame.pop_long()?; // lastModified
            if frame.pop_int()? != 1 {
                return Err(
                    Exception::UnsupportedOperationException("ZIP open mode".into()).into(),
                );
            }
            let path = super::native_io::path(pop_ref(frame)?, heap, space)?;
            let Some(&Reference(id)) = frame.local.first() else {
                return Err(invalid());
            };
            let file = File::open(path).map_err(io_error)?;
            let raw = file.try_clone().map_err(io_error)?;
            let zip = ZipArchive::new(ZipReader::new(file)).map_err(|e| io_error(e.into()))?;
            heap.archives
                .lock()
                .unwrap()
                .insert(id, Archive { zip, raw });
            Long(id.into())
        }
        "close" => {
            heap.archives
                .lock()
                .unwrap()
                .remove(&(frame.pop_long()? as u32));
            return Ok(());
        }
        "freeEntry" => {
            // 索引不单独分配内存，生命周期随 ZipFile。
            frame.pop_long()?;
            frame.pop_long()?;
            return Ok(());
        }
        "getTotal" | "getManifestNum" | "startsWithLOC" | "getCommentBytes" => {
            let id = frame.pop_long()? as u32;
            let archives = heap.archives.lock().unwrap();
            let zip = &archives.get(&id).ok_or_else(invalid)?.zip;
            match op {
                "getTotal" => Int(zip.len() as i32),
                "getManifestNum" => Int(zip
                    .file_names()
                    .filter(|n| n.eq_ignore_ascii_case("META-INF/MANIFEST.MF"))
                    .count() as i32),
                "startsWithLOC" => Int((!zip.is_empty() && zip.offset() == 0) as i32),
                _ => {
                    let bytes = zip.comment().to_vec();
                    drop(archives);
                    array(stack, heap, space, &bytes)?
                }
            }
        }
        "getMetaInfEntryNames" => {
            let id = pop_ref(frame)?;
            let archives = heap.archives.lock().unwrap();
            let zip = &archives.get(&id).ok_or_else(invalid)?.zip;
            let names: Vec<_> = zip
                .file_names()
                .filter(|name| {
                    name.get(..9)
                        .is_some_and(|p| p.eq_ignore_ascii_case("META-INF/"))
                })
                .map(str::to_owned)
                .collect();
            drop(archives);
            let class = space.class_id("java/lang/String");
            let dest =
                heap.alloc(stack, space)
                    .reference_array(class as u32, names.len() as u32, 1, 12)?
                    as u32;
            for (i, name) in names.into_iter().enumerate() {
                let text = java::create_string_object(name, stack, heap, space)?;
                heap.put_reference_array_element(dest, i, text.into());
            }
            Reference(dest)
        }
        "getNextEntry" => {
            let index = frame.pop_int()? as usize;
            let id = frame.pop_long()? as u32;
            let archives = heap.archives.lock().unwrap();
            let zip = &archives.get(&id).ok_or_else(invalid)?.zip;
            Long(if index < zip.len() {
                (id as i64) << 32 | index as i64
            } else {
                0
            })
        }
        "getEntry" => {
            let slash = desc == "(J[BZ)J" && frame.pop_int()? != 0;
            let bytes = pop_ref(frame)?;
            let id = frame.pop_long()? as u32;
            let name = (0..heap.get_array_length(bytes) as usize)
                .map(|i| heap.get_basic_array_element(bytes, i).1.unwrap() as u8)
                .collect();
            let name = String::from_utf8(name).map_err(|_| invalid())?;
            let archives = heap.archives.lock().unwrap();
            let zip = &archives.get(&id).ok_or_else(invalid)?.zip;
            let mut index = zip.index_for_name(&name);
            if index.is_none() && slash {
                index = zip.index_for_name(&(name + "/"));
            }
            Long(index.map_or(0, |i| (id as i64) << 32 | i as i64))
        }
        "read" => {
            let (dest, range) = byte_range(frame, heap)?;
            let pos = frame.pop_long()? as u64;
            let handle = frame.pop_long()?;
            let id = frame.pop_long()? as u32;
            if (handle >> 32) as u32 != id {
                return Err(invalid());
            }
            let mut archives = heap.archives.lock().unwrap();
            let Archive { zip, raw } = archives.get_mut(&id).ok_or_else(invalid)?;
            let entry = zip
                .by_index_raw(handle as u32 as usize)
                .map_err(|e| io_error(e.into()))?;
            let remaining = entry
                .compressed_size()
                .checked_sub(pos)
                .ok_or_else(invalid)?;
            let start = entry
                .data_start()
                .and_then(|s| s.checked_add(pos))
                .ok_or_else(invalid)?;
            drop(entry);
            raw.seek(SeekFrom::Start(start)).map_err(io_error)?;
            let mut bytes = vec![0; range.len().min(65536).min(remaining as usize)];
            let count = raw.read(&mut bytes).map_err(io_error)?;
            for (i, b) in range.zip(&bytes[..count]) {
                heap.put_basic_array_element(dest, i, (*b).into());
            }
            Int(count as i32)
        }
        _ => {
            let which = if op == "getEntryBytes" {
                frame.pop_int()?
            } else {
                0
            };
            let handle = frame.pop_long()?;
            let id = (handle >> 32) as u32;
            let mut archives = heap.archives.lock().unwrap();
            let Archive { zip, raw } = archives.get_mut(&id).ok_or_else(invalid)?;
            let entry = zip
                .by_index_raw(handle as u32 as usize)
                .map_err(|e| io_error(e.into()))?;
            match op {
                "getEntryCrc" => Long(entry.crc32().into()),
                "getEntrySize" => Long(entry.size() as i64),
                "getEntryCSize" => Long(entry.compressed_size() as i64),
                "getEntryMethod" => Int(match entry.compression() {
                    zip::CompressionMethod::Stored => 0,
                    zip::CompressionMethod::Deflated => 8,
                    _ => return Err(io_error(io::Error::other("Unsupported ZIP compression"))),
                }),
                "getEntryTime" => Long(
                    entry
                        .last_modified()
                        .map_or(-1, |d| (d.datepart() as i64) << 16 | d.timepart() as i64),
                ),
                "getEntryFlag" => {
                    let start = entry.central_header_start();
                    raw.seek(SeekFrom::Start(start + 8)).map_err(io_error)?;
                    let mut flag = [0; 2];
                    raw.read_exact(&mut flag).map_err(io_error)?;
                    Int(u16::from_le_bytes(flag) as i32)
                }
                "getEntryBytes" => {
                    let bytes = match which {
                        0 => entry.name_raw(),
                        1 => entry.extra_data().unwrap_or_default(),
                        2 => entry.comment().as_bytes(),
                        _ => return Err(invalid()),
                    }
                    .to_vec();
                    drop(entry);
                    drop(archives);
                    array(stack, heap, space, &bytes)?
                }
                _ => unreachable!(),
            }
        }
    };
    stack.last_mut().unwrap().op_stack.push(result);
    Ok(())
}
