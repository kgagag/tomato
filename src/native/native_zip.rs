use super::native_io::{byte_range, pop_ref};
use crate::{
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Long, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

pub(crate) enum Stream {
    Deflate(Compress),
    Inflate(Decompress, bool),
}

fn invalid() -> Exception {
    Exception::IllegalArgumentException("Invalid ZIP stream".into())
}

fn level(n: i32) -> Result<Compression, Throwable> {
    match n {
        -1 => Ok(Compression::default()),
        0..=9 => Ok(Compression::new(n as u32)),
        _ => Err(invalid().into()),
    }
}

pub fn run(
    frame: &mut StackFrame,
    heap: &mut Heap,
    space: &Metaspace,
    class: &str,
    op: &str,
) -> Result<(), Throwable> {
    if op == "init" {
        // JDK 8 只在构造器中调用 init。使用 Java 对象 ID 作句柄，end 或 GC 都能释放。
        let Some(&Reference(id)) = frame.local.first() else {
            return Err(invalid().into());
        };
        let header = frame.pop_int()? == 0;
        let stream = if class == "java/util/zip/Deflater" {
            if frame.pop_int()? != 0 {
                return Err(invalid().into());
            }
            Stream::Deflate(Compress::new(level(frame.pop_int()?)?, header))
        } else {
            Stream::Inflate(Decompress::new(header), header)
        };
        heap.zip_streams.lock().unwrap().insert(id, stream);
        frame.op_stack.push(Long(id.into()));
        return Ok(());
    }

    if op == "reset" || op == "end" {
        let id = frame.pop_long()? as u32;
        if op == "end" {
            heap.zip_streams.lock().unwrap().remove(&id);
        } else {
            match heap
                .zip_streams
                .lock()
                .unwrap()
                .get_mut(&id)
                .ok_or_else(invalid)?
            {
                Stream::Deflate(s) => s.reset(),
                Stream::Inflate(s, header) => s.reset(*header),
            }
        }
        return Ok(());
    }

    let flush = if op == "deflateBytes" {
        frame.pop_int()?
    } else {
        0
    };
    let (dst, range) = byte_range(frame, heap)?;
    let handle = frame.pop_long()?;
    let id = pop_ref(frame)?;
    if handle != i64::from(id) {
        return Err(invalid().into());
    }
    let fields = &space.classes[space.class_id(class)].field_info;
    let off = heap.get_field_i32(id, fields["off"].offset);
    let len = heap.get_field_i32(id, fields["len"].offset);
    let buf = heap
        .get_field_ptr(id, fields["buf"].offset)
        .ok_or_else(invalid)?;
    if heap.get_array_info(buf) != (None, 8, 1)
        || off < 0
        || len < 0
        || off > heap.get_array_length(buf) as i32 - len
    {
        return Err(invalid().into());
    }
    let input: Vec<u8> = (off..off + len)
        .map(|i| heap.get_basic_array_element(buf, i as usize).1.unwrap() as u8)
        .collect();
    let mut output = vec![0; range.len()];
    let mut stream = heap
        .zip_streams
        .lock()
        .unwrap()
        .remove(&id)
        .ok_or_else(invalid)?;
    let result = process(
        &mut stream,
        heap,
        id,
        |key| fields[key].offset,
        &input,
        &mut output,
        flush,
    );
    heap.zip_streams.lock().unwrap().insert(id, stream);
    let (status, read, written) = result?;
    // 计数器由 JDK 根据剩余输入和本次返回值更新。
    heap.put_field_i32(id, fields["off"].offset, off + read as i32);
    heap.put_field_i32(id, fields["len"].offset, len - read as i32);
    if status == Status::StreamEnd {
        heap.put_field_i8(id, fields["finished"].offset, 1);
    }
    for (i, &byte) in range.zip(&output[..written]) {
        heap.put_basic_array_element(dst, i, byte.into());
    }
    frame.op_stack.push(Int(written as i32));
    Ok(())
}

fn process(
    stream: &mut Stream,
    heap: &mut Heap,
    id: u32,
    offset: impl Fn(&str) -> u32,
    input: &[u8],
    output: &mut [u8],
    flush: i32,
) -> Result<(Status, usize, usize), Throwable> {
    match stream {
        Stream::Deflate(s) => {
            if heap.get_field_i8(id, offset("setParams")) != 0 {
                if heap.get_field_i32(id, offset("strategy")) != 0 {
                    return Err(Exception::UnsupportedOperationException(
                        "Deflater strategy".into(),
                    )
                    .into());
                }
                s.set_level(level(heap.get_field_i32(id, offset("level")))?)
                    .map_err(|_| invalid())?;
                heap.put_field_i8(id, offset("setParams"), 0);
            }
            let mode = if heap.get_field_i8(id, offset("finish")) != 0 {
                FlushCompress::Finish
            } else {
                match flush {
                    0 => FlushCompress::None,
                    2 => FlushCompress::Sync,
                    3 => FlushCompress::Full,
                    _ => return Err(invalid().into()),
                }
            };
            let (r, w) = (s.total_in(), s.total_out());
            let status = s.compress(input, output, mode).map_err(|_| invalid())?;
            Ok((
                status,
                (s.total_in() - r) as usize,
                (s.total_out() - w) as usize,
            ))
        }
        Stream::Inflate(s, _) => {
            let (r, w) = (s.total_in(), s.total_out());
            let status = s
                .decompress(input, output, FlushDecompress::None)
                .map_err(|e| Exception::DataFormatException(e.to_string()))?;
            Ok((
                status,
                (s.total_in() - r) as usize,
                (s.total_out() - w) as usize,
            ))
        }
    }
}
