//! 只构造当前直线片段的结果。所有输入只读，分配失败可以从 new 重新解释。
use crate::runtime::{heap::Heap, metaspace::Metaspace};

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

fn decimal(n: i32, buf: &mut [u16]) -> Option<usize> {
    if (n as u32) < 10 {
        *buf.first_mut()? = u16::from(b'0') + n as u16;
        return Some(1);
    }
    let mut x = n.unsigned_abs();
    let digits = x.checked_ilog10().unwrap_or(0) as usize + 1;
    let size = digits + usize::from(n < 0);
    let out = buf.get_mut(..size)?;
    if n < 0 {
        out[0] = u16::from(b'-');
    }
    for unit in out.iter_mut().rev().take(digits) {
        *unit = u16::from(b'0') + (x % 10) as u16;
        x /= 10;
    }
    Some(size)
}

impl Plan {
    pub fn build(&self, heap: &mut Heap, space: &Metaspace, args: &[u64]) -> Option<u32> {
        let mut buf = [0u16; 256];
        let mut used = 0;
        let mut capacity = 16;
        for (input, &arg) in self.inputs.iter().zip(args) {
            let v = arg as u32;
            let tail = &mut buf[used..];
            used += match input {
                Part::Capacity => {
                    // 负数和大容量走原构造器，保留 NegativeArraySizeException 和分配行为。
                    if v as usize > tail.len() {
                        return None;
                    }
                    capacity = v as usize;
                    continue;
                }
                Part::Unit => {
                    *tail.first_mut()? = v as u16;
                    1
                }
                Part::Decimal => decimal(v as i32, tail)?,
                Part::Text if v == 0 => {
                    tail.get_mut(..4)?
                        .copy_from_slice(&(*b"null").map(u16::from));
                    4
                }
                Part::Text => {
                    if heap.instance_class(v)? as usize != self.string {
                        return None;
                    }
                    let text = heap.char_array(heap.raw_reference(v, self.value)?)?;
                    text.copy_to(tail.get_mut(..text.len)?)?;
                    text.len
                }
            };
            if used > capacity {
                capacity = used.max(2 * capacity + 2);
            }
        }
        if self.builder.is_none() {
            if let Some(id) =
                heap.try_string_pair(&space.classes[self.string], self.value, &buf[..used])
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
        heap.init_chars(array, &buf[..used])?;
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
