//! Arrays.equals / fill。只在完整的 32 位单元上批量操作，不改变堆的原子访问宽度。
use super::*;

impl ArrayView<'_> {
    pub(crate) fn primitive_equals(&self, other: &Self) -> bool {
        debug_assert!(self.kind == other.kind && self.len == other.len && self.kind != 12);
        let width = primitive_width(self.kind) as usize;
        let mut start = 0;
        if width <= 4 && self.kind != 6 && (self.key | other.key) & SPLIT == 0 {
            let words = self.len as usize * width / 4;
            let a = &self.heap.array_words32(self.key)[..words];
            let b = &self.heap.array_words32(other.key)[..words];
            if a.iter()
                .zip(b)
                .any(|(x, y)| x.load(Acquire) != y.load(Acquire))
            {
                return false;
            }
            start = words * 4 / width;
        }
        // Java 将不同 NaN 视作相等，正零和负零则不同。
        (start..self.len as usize).all(|i| {
            let a = self.get(i).unwrap();
            let b = other.get(i).unwrap();
            a == b
                || match self.kind {
                    6 => f32::from_bits(a as u32).is_nan() && f32::from_bits(b as u32).is_nan(),
                    7 => f64::from_bits(a).is_nan() && f64::from_bits(b).is_nan(),
                    _ => false,
                }
        })
    }

    pub(crate) fn fill_primitive(&self, bits: u64) {
        debug_assert_ne!(self.kind, 12);
        let width = primitive_width(self.kind) as usize;
        let mut start = 0;
        let bits = if self.kind == 4 { bits & 1 } else { bits };
        if width <= 4 && self.key & SPLIT == 0 {
            let n = self.len as usize * width / 4;
            let word = match width {
                1 => (bits as u8 as u32) * 0x01010101,
                2 => (bits as u16 as u32) * 0x00010001,
                _ => bits as u32,
            };
            for x in &self.heap.array_words32(self.key)[..n] {
                x.store(word, Release);
            }
            start = n * 4 / width;
        }
        for i in start..self.len as usize {
            self.put(i, bits);
        }
    }
}

impl Chars<'_> {
    // 读取连续 UTF-16 只需每两个码元做一次原子读。分段时按逻辑下标定位。
    #[inline]
    pub(crate) fn read_units(self, dst: &mut [u16]) {
        assert_eq!(dst.len(), self.len);
        if self.start & SPLIT != 0 {
            for (unit, ch) in dst.iter_mut().zip(self.iter()) {
                *unit = ch;
            }
            return;
        }
        let (pairs, tail) = dst.as_chunks_mut::<2>();
        for (i, pair) in pairs.iter_mut().enumerate() {
            let bits = self.heap.word32(self.start + 8 + i * 4).load(Acquire);
            *pair = [bits as u16, (bits >> 16) as u16];
        }
        if let [last] = tail {
            *last = self
                .heap
                .word32(self.start + 8 + pairs.len() * 4)
                .load(Acquire) as u16;
        }
    }

    pub(crate) fn java_hash(self) -> i32 {
        if self.start & SPLIT != 0 {
            return self
                .iter()
                .fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c.into()));
        }
        // 按堆中原有的 32 位宽度读取两个 UTF-16 码元，奇数尾部不读填充字符。
        let words = self.heap.array_words32(self.start);
        let mut hash = 0i32;
        for pair in &words[..self.len / 2] {
            let bits = pair.load(Acquire);
            let add = (bits & 65535) * 31 + (bits >> 16);
            hash = hash.wrapping_mul(961).wrapping_add(add as i32);
        }
        if !self.len.is_multiple_of(2) {
            let last = words[self.len / 2].load(Acquire) & 65535;
            hash = hash.wrapping_mul(31).wrapping_add(last as i32);
        }
        hash
    }

    pub(crate) fn java_compare(self, other: Self) -> i32 {
        let len = self.len.min(other.len);
        let mut start = 0;
        if (self.start | other.start) & SPLIT == 0 {
            let left = &self.heap.array_words32(self.start)[..len / 2];
            let right = &other.heap.array_words32(other.start)[..len / 2];
            for (a, b) in left.iter().zip(right) {
                let x = a.load(Acquire);
                let y = b.load(Acquire);
                if x != y {
                    // 字符按 UTF-16 码元顺序比较，低半字在前。
                    let first = i32::from(x as u16) - i32::from(y as u16);
                    if first != 0 {
                        return first;
                    }
                    return (x >> 16) as i32 - (y >> 16) as i32;
                }
            }
            start = len & !1;
        }
        for i in start..len {
            let diff = i32::from(self.get(i).unwrap()) - i32::from(other.get(i).unwrap());
            if diff != 0 {
                return diff;
            }
        }
        self.len as i32 - other.len as i32
    }

    // 追加到已发布的 char[] 时，两端的半字仍用 CAS 保留相邻码元。
    #[inline]
    pub(crate) fn write_units(self, mut pos: usize, mut units: &[u16]) {
        assert!(pos <= self.len && units.len() <= self.len - pos);
        let write_one = |i, c| {
            self.heap
                .write(self.heap.position(self.start, 8 + i * 2), 2, u64::from(c))
        };
        if self.start & SPLIT != 0 {
            for (i, &unit) in units.iter().enumerate() {
                write_one(pos + i, unit);
            }
            return;
        }
        if !pos.is_multiple_of(2) && !units.is_empty() {
            write_one(pos, units[0]);
            pos += 1;
            units = &units[1..];
        }
        let base = self.start + 8 + pos * 2;
        let (pairs, tail) = units.as_chunks::<2>();
        for (i, &[a, b]) in pairs.iter().enumerate() {
            let word = u32::from(a) | (u32::from(b) << 16);
            self.heap.word32(base + i * 4).store(word, Release);
        }
        if let [last] = tail {
            write_one(pos + pairs.len() * 2, *last);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(heap: &mut Heap, fragmented: bool) {
        let left = heap.create_basic_array(5, 15, 1).unwrap() as u32;
        let right = heap.create_basic_array(5, 15, 1).unwrap() as u32;
        assert_eq!(!heap.contiguous(left), fragmented);
        let a = heap.array_view(left).unwrap();
        let b = heap.array_view(right).unwrap();
        a.fill_primitive(0xd800);
        b.fill_primitive(0xd800);
        let x = heap.char_array(left).unwrap();
        let y = heap.char_array(right).unwrap();
        for pos in 0..=10 {
            x.write_units(pos, &[0, 65535, 49, 50, 51]);
            let mut copied = [0u16; 15];
            x.read_units(&mut copied);
            assert!(copied.into_iter().eq(x.iter()));
            for (i, c) in [0, 65535, 49, 50, 51].into_iter().enumerate() {
                b.put(pos + i, c);
            }
            assert!(a.primitive_equals(&b));
            assert_eq!(x.java_compare(y), 0);
            assert_eq!(
                x.java_hash(),
                y.iter()
                    .fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c.into()))
            );
        }
        b.put(14, 52);
        assert!(!a.primitive_equals(&b));
        assert_eq!(x.java_compare(y), -1);
    }

    #[test]
    fn packed_char_operations_preserve_neighbors_and_odd_tail() {
        check(&mut Heap::with_limit(1024), false);
    }

    #[test]
    fn char_operations_on_split_arrays() {
        let mut heap = Heap::with_limit(1024);
        heap.enable_concurrent_gc().unwrap();
        for i in 0..128 {
            let id = heap.create_basic_array(8, 0, 1).unwrap();
            if i % 2 == 0 {
                heap.roots.temporary.push(id as u32);
            }
        }
        heap.standalone().collect().unwrap();
        check(&mut heap, true);
    }
}
