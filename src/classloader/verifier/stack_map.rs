//! StackMapTable 用前一帧和偏移增量压缩。这里先按值还原，再展开成局部变量槽。
use super::{Frame, JvmError, Method, Type};
use byteorder::{BigEndian, ReadBytesExt};
use std::collections::HashMap;
use Type::*;

struct Reader<'a> {
    bytes: &'a [u8],
    method: &'a Method<'a>,
    starts: &'a [bool],
}

impl Reader<'_> {
    fn invalid(&self) -> JvmError {
        self.method.format("Malformed StackMapTable")
    }

    fn byte(&mut self) -> Result<u8, JvmError> {
        self.bytes.read_u8().map_err(|_| self.invalid())
    }

    fn short(&mut self) -> Result<usize, JvmError> {
        self.bytes
            .read_u16::<BigEndian>()
            .map(usize::from)
            .map_err(|_| self.invalid())
    }

    fn value(&mut self) -> Result<Type, JvmError> {
        Ok(match self.byte()? {
            0 => Top,
            1 => Int,
            2 => Float,
            3 => Double,
            4 => Long,
            5 => Null,
            6 if self.method.constructor => This,
            7 => {
                let index = self.short()?;
                let name = self
                    .method
                    .class_name(index as u16)
                    .map_err(|_| self.invalid())?;
                Type::reference(name)
            }
            8 => {
                let offset = self.short()?;
                if self.starts.get(offset) != Some(&true)
                    || self.method.code.body.code[offset] != 0xbb
                {
                    return Err(self.method.format("Invalid uninitialized object offset"));
                }
                New(offset as u16)
            }
            _ => return Err(self.invalid()),
        })
    }
}

pub(super) fn read(
    method: &Method,
    initial: &[Type],
    starts: &[bool],
) -> Result<HashMap<usize, Frame>, JvmError> {
    let mut frames = HashMap::new();
    let Some(bytes) = method.code.stack_map.as_deref() else {
        return Ok(frames);
    };
    let mut r = Reader {
        bytes,
        method,
        starts,
    };
    let mut locals = initial.to_vec();
    // same_frame 和 same_locals 不复制局部变量，只有写入时才分配新槽表。
    let mut base = Frame::new(initial);
    let mut next = 0;
    for _ in 0..r.short()? {
        let tag = r.byte()?;
        let delta = match tag {
            0..=63 => tag as usize,
            64..=127 => (tag - 64) as usize,
            247..=255 => r.short()?,
            _ => return Err(r.invalid()),
        };
        let pc = next + delta;
        if starts.get(pc) != Some(&true) {
            return Err(method.error(pc, "Stack map is not at an instruction boundary"));
        }
        next = pc + 1;
        match tag {
            248..=250 => {
                let len = locals
                    .len()
                    .checked_sub((251 - tag) as usize)
                    .ok_or_else(|| r.invalid())?;
                locals.truncate(len);
            }
            252..=254 => {
                for _ in 251..tag {
                    locals.push(r.value()?);
                }
            }
            255 => {
                locals.clear();
                for _ in 0..r.short()? {
                    locals.push(r.value()?);
                }
            }
            _ => {}
        }
        if matches!(tag, 248..=250 | 252..=255) {
            base = Frame::new(&locals);
        }
        let mut frame = base.clone();
        let count = match tag {
            64..=127 | 247 => 1,
            255 => r.short()?,
            _ => 0,
        };
        for _ in 0..count {
            frame.push(r.value()?);
        }
        if frame.depth > method.code.max_stack as usize
            || frame.locals.len() > method.code.max_locals as usize
        {
            return Err(r.invalid());
        }
        frames.insert(pc, frame);
    }
    if !r.bytes.is_empty() {
        return Err(r.invalid());
    }
    Ok(frames)
}
