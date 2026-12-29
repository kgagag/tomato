//! 只构造当前直线片段的结果。所有输入只读，分配失败可以从 new 重新解释。
use crate::runtime::{heap::Heap, metaspace::Metaspace};

pub(super) const MAX_PARTS: usize = 12;

#[derive(Clone, Copy)]
pub(super) enum Part {
    Capacity,
    Text,
    Unit,
    Decimal,
}

pub(super) struct Plan {
    pub inputs: Vec<Part>,
    pub string: usize,
    pub value: u32,
    // 未遇到 toString 时仍需返回真实的 StringBuilder，保留可观察的 capacity()。
    pub builder: Option<(usize, u32, u32)>,
}

// 保存 Java 数组编号，不跨分配持有堆地址。i32 连同负号最多 11 个码元。
#[derive(Clone, Copy)]
enum Piece {
    Text(u32),
    Inline([u16; 11]),
}

pub(super) extern "C" fn decimal_len(n: i32) -> usize {
    n.unsigned_abs().checked_ilog10().unwrap_or(0) as usize + 1 + usize::from(n < 0)
}

pub(super) fn decimal(n: i32, buf: &mut [u16; 11]) -> usize {
    if (n as u32) < 10 {
        buf[0] = u16::from(b'0') + n as u16;
        return 1;
    }
    let mut x = n.unsigned_abs();
    let size = decimal_len(n);
    let out = &mut buf[..size];
    if n < 0 {
        out[0] = u16::from(b'-');
    }
    for unit in out[usize::from(n < 0)..].iter_mut().rev() {
        *unit = u16::from(b'0') + (x % 10) as u16;
        x /= 10;
    }
    size
}

impl Plan {
    // 短片段先在栈上拼好，按每次 append 模拟容量变化。回退前不能改变原构建器。
    pub fn append(&self, heap: &mut Heap, space: &Metaspace, id: u32, args: &[u64]) -> Option<u32> {
        let (class, value, count) = self.builder?;
        if id == 0 || !heap.is_published(id) || heap.instance_class(id)? as usize != class {
            return None;
        }
        let dst = heap.raw_reference(id, value)?;
        let buffer = heap.char_array(dst)?;
        let pos = heap.get_field_i32(id, count) as usize;
        let mut capacity = buffer.len;
        if pos > capacity {
            return None;
        }
        let mut data = [0u16; 64];
        let mut n = 0;
        for (kind, arg) in self.inputs.iter().zip(args.get(..self.inputs.len())?) {
            let v = *arg as u32;
            let rest = &mut data[n..];
            n += match kind {
                Part::Text if v == 0 => {
                    rest.get_mut(..4)?.copy_from_slice(&[110, 117, 108, 108]);
                    4
                }
                Part::Text => {
                    if !heap.is_published(v) || heap.instance_class(v)? as usize != self.string {
                        return None;
                    }
                    let chars = heap.char_array(heap.raw_reference(v, self.value)?)?;
                    chars.read_units(rest.get_mut(..chars.len)?);
                    chars.len
                }
                Part::Unit => {
                    *rest.first_mut()? = v as u16;
                    1
                }
                Part::Decimal => decimal(v as i32, rest.first_chunk_mut()?),
                Part::Capacity => return None,
            };
            if pos + n > capacity {
                // 第二次扩容可能抛出 OOM，保留 Java 逐步追加和扩容的顺序。
                if capacity != buffer.len {
                    return None;
                }
                capacity = (pos + n).max(capacity * 2 + 2);
                if capacity > 65536 {
                    return None;
                }
            }
        }
        let old = buffer.len;
        if capacity == old {
            buffer.write_units(pos, &data[..n]);
        } else {
            let new = heap
                .jit_alloc(space)
                .basic_array(5, capacity as u32, 1)
                .ok()? as u32;
            heap.copy_array(dst, 0, new, 0, old);
            heap.init_chars(new, pos, &data[..n]);
            heap.put_field_reference(id, value, new);
        }
        heap.put_field_i32(id, count, (pos + n) as i32);
        Some(id)
    }

    pub fn build(&self, heap: &mut Heap, space: &Metaspace, args: &[u64]) -> Option<u32> {
        let mut pieces = [(Piece::Text(0), 0); MAX_PARTS];
        let mut count = 0;
        let mut used = 0usize;
        let mut capacity = 16usize;
        for (input, &arg) in self.inputs.iter().zip(args.get(..self.inputs.len())?) {
            let v = arg as u32;
            let mut buf = [0; 11];
            let (piece, len) = match input {
                Part::Capacity => {
                    // 负数和大容量走原构造器，保留 NegativeArraySizeException 和分配行为。
                    if v > 256 {
                        return None;
                    }
                    capacity = v as usize;
                    continue;
                }
                Part::Unit => {
                    buf[0] = v as u16;
                    (Piece::Inline(buf), 1)
                }
                Part::Decimal => {
                    let len = decimal(v as i32, &mut buf);
                    (Piece::Inline(buf), len)
                }
                Part::Text if v == 0 => {
                    buf[..4].copy_from_slice(&(*b"null").map(u16::from));
                    (Piece::Inline(buf), 4)
                }
                Part::Text => {
                    if heap.instance_class(v)? as usize != self.string {
                        return None;
                    }
                    let array = heap.raw_reference(v, self.value)?;
                    (Piece::Text(array), heap.char_array(array)?.len)
                }
            };
            used = used.checked_add(len)?;
            *pieces.get_mut(count)? = (piece, len);
            count += 1;
            if used > capacity {
                capacity = used.max(2 * capacity + 2);
                // 接近 JDK 8 的数组上限时交给原构造器处理扩容和异常。
                if capacity > i32::MAX as usize - 8 {
                    return None;
                }
            }
        }
        // 所有输入校验完后才分配。每段只写一次，长前缀不再经过临时缓冲区。
        let fill = |heap: &Heap, array| {
            let mut pos = 0;
            for (piece, len) in &pieces[..count] {
                match piece {
                    Piece::Text(src) => heap.copy_array(*src, 0, array, pos, *len),
                    Piece::Inline(buf) => heap.init_chars(array, pos, &buf[..*len]),
                }
                pos += len;
            }
        };
        if self.builder.is_none() {
            if let Some(id) =
                heap.try_string_pair(&space.classes[self.string], self.value, used as u32, fill)
            {
                return Some(id);
            }
        }
        let (class, value, length) = match self.builder {
            Some((class, value, _)) => (class, value, capacity),
            None => (self.string, self.value, used),
        };
        let array = heap
            .jit_alloc(space)
            .basic_array(5, length as u32, 1)
            .ok()? as u32;
        fill(heap, array);
        let object = heap.jit_alloc(space).object(class).ok()? as u32;
        heap.put_field_reference(object, value, array);
        if let Some((_, _, count)) = self.builder {
            heap.put_field_i32(object, count, used as i32);
        }
        Some(object)
    }
}

// String.concat("") 保留接收者的对象身份，其他非空后缀必须产生新对象。
pub(super) fn join(
    heap: &mut Heap,
    space: &Metaspace,
    class: usize,
    value: u32,
    left: u32,
    right: u32,
) -> Option<u32> {
    if left == 0
        || heap.instance_class(left)? as usize != class
        || right == 0
        || heap.instance_class(right)? as usize != class
    {
        return None;
    }
    let suffix = heap.raw_reference(right, value)?;
    let m = heap.char_array(suffix)?.len;
    if m == 0 {
        return Some(left);
    }
    let prefix = heap.raw_reference(left, value)?;
    let n = heap.char_array(prefix)?.len;
    let len = n.checked_add(m)?;
    if len > i32::MAX as usize {
        return None;
    }
    let chars = heap.jit_alloc(space).basic_array(5, len as u32, 1).ok()? as u32;
    heap.copy_array(prefix, 0, chars, 0, n);
    heap.copy_array(suffix, 0, chars, n, m);
    let id = heap.jit_alloc(space).object(class).ok()? as u32;
    heap.put_field_reference(id, value, chars);
    Some(id)
}
