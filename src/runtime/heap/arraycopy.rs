use super::*;
impl Heap {
    // 只对连续的窄数组建立视图，不包含头部。
    pub(super) fn array_words32(&self, start: usize) -> &[AtomicU32] {
        assert_eq!(start & SPLIT, 0);
        let tag = self.word32(start).load(Relaxed);
        let width = array_width(tag);
        assert!(width <= 4);
        let len = self.word32(start + 4).load(Relaxed);
        let size = array_bytes(len, width) as usize;
        // SAFETY: 已确认是连续窄数组，长度取自数组头。复制期间没有安全点。
        let header = ARRAY_HEADER_SIZE as usize;
        unsafe { self.narrow_words(start + header, size - header) }
    }

    // 调用者必须确认整个范围已分配给同一连续对象，且只按 32 位原子宽度访问。
    #[inline]
    pub(super) unsafe fn narrow_words(&self, start: usize, size: usize) -> &[AtomicU32] {
        debug_assert!((start | size).is_multiple_of(8));
        debug_assert!((start / 8..(start + size) / 8).all(|word| !self.wide.contains(word)));
        let words = &self.memory[start / 8..][..size / 8];
        // SAFETY: 底层存储按 8 字节对齐，调用者保证切片范围内的原子宽度。
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<AtomicU32>(), words.len() * 2) }
    }

    // 一段内的原子复制。byte/short 只在目标字的边缘做 CAS，完整的字一次写入。
    pub(super) fn copy_segment(
        &self,
        src: usize,
        dst: usize,
        bytes: usize,
        width: usize,
        reverse: bool,
        refs: bool,
    ) {
        let mut left = bytes;
        while left != 0 {
            let edge = if reverse { left } else { bytes - left };
            let step = if width < 4 && left >= 4 && (dst + edge).is_multiple_of(4) {
                4
            } else {
                width
            };
            let pos = if reverse { left - step } else { edge };
            let (from, to) = (src + pos, dst + pos);
            if refs {
                self.store_reference(self.word32(to), self.word32(from).load(Acquire));
            } else if step == 8 {
                self.word64(to)
                    .store(self.word64(from).load(Acquire), Release);
            } else if step == 4 {
                let shift = (from & 3) * 8;
                let mut bits = self.word32(from).load(Acquire);
                if shift != 0 {
                    let high = self.word32(from + 3).load(Acquire);
                    bits = (bits >> shift) | (high << (32 - shift));
                }
                self.word32(to).store(bits, Release);
            } else {
                self.write(to, step, self.read(from, step));
            }
            left -= step;
        }
    }

    // System.arraycopy 在解释器和 JIT 中共用的路径。失败前不修改目标。
    #[inline]
    pub(crate) fn try_copy_primitive(
        &self,
        src: u32,
        from: u32,
        dst: u32,
        to: u32,
        len: u32,
    ) -> bool {
        if src == dst || src == 0 || dst == 0 {
            return false;
        }
        let a = self.location(src);
        let b = self.location(dst);
        if (a | b) & SPLIT != 0 {
            return false;
        }
        let tag = self.word32(a).load(Relaxed);
        if tag != self.word32(b).load(Relaxed) || !matches!(tag, 4..=6 | 8..=10) {
            return false;
        }
        // 使用宽加法防止溢出。负下标转为 u32 后也会被拒绝。
        let fits = |base, pos: u32| {
            let length = self.word32(base + 4).load(Relaxed);
            u64::from(pos) + u64::from(len) <= u64::from(length)
        };
        if !fits(a, from) || !fits(b, to) {
            return false;
        }
        let width = primitive_width(tag as u8) as usize;
        let from = from as usize * width;
        let to = to as usize * width;
        let bytes = len as usize * width;
        let start = a + ARRAY_HEADER_SIZE as usize + from;
        let target = b + ARRAY_HEADER_SIZE as usize + to;
        if len == 1 {
            self.write(target, width, self.read(start, width));
            return true;
        }
        if (from | to | bytes) & 3 == 0 {
            // 已检查两端的类型和范围，直接取这次复制的整字，避免重读数组头。
            let words = |pos: usize| {
                let skip = pos & 7;
                // SAFETY: 数组连续且只含窄槽。向外对齐到 8 字节不会越过数组的尾部填充。
                let view =
                    unsafe { self.narrow_words(pos - skip, (bytes + skip).next_multiple_of(8)) };
                &view[skip / 4..(skip + bytes) / 4]
            };
            Self::copy_aligned_words(words(start), words(target));
        } else {
            self.copy_words(a, from, b, to, bytes, width);
        }
        true
    }

    #[inline]
    pub(super) fn copy_aligned_words(src: &[AtomicU32], dst: &[AtomicU32]) {
        #[cfg(all(target_arch = "aarch64", target_feature = "neon", not(miri)))]
        let (src, dst) = {
            let (reads, tail) = src.as_chunks::<4>();
            let (writes, rest) = dst.as_chunks::<4>();
            Self::copy_neon(reads, writes);
            (tail, rest)
        };
        for (x, y) in src.iter().zip(dst) {
            y.store(x.load(Acquire), Release);
        }
    }

    // 每组 16 字节。主循环一次搬 4 组，最后处理不足 4 组的部分。
    #[cfg(all(target_arch = "aarch64", target_feature = "neon", not(miri)))]
    #[inline]
    pub(super) fn copy_neon(src: &[[AtomicU32; 4]], dst: &[[AtomicU32; 4]]) {
        let groups = src.len().min(dst.len());
        if groups == 0 {
            return;
        }
        // 将复制前的访问排在目标写入之前，将源读取排在复制后的访问之前。
        std::sync::atomic::fence(Release);
        // SAFETY: 两端是不同数组内对齐的 32 位单元，期间没有安全点。
        // LD1/ST1 的 .4s 按每个 32 位元素访存，不能换成整宽的 LDR/STR Q。
        unsafe {
            std::arch::asm!(
                "cbz {blocks}, 3f",
                "2:",
                "ld1 {{v0.4s, v1.4s, v2.4s, v3.4s}}, [{src}], #64",
                "st1 {{v0.4s, v1.4s, v2.4s, v3.4s}}, [{dst}], #64",
                "subs {blocks}, {blocks}, #1",
                "b.ne 2b",
                "3:",
                "cbz {tail}, 5f",
                "4:",
                "ld1 {{v0.4s}}, [{src}], #16",
                "st1 {{v0.4s}}, [{dst}], #16",
                "subs {tail}, {tail}, #1",
                "b.ne 4b",
                "5:",
                src = inout(reg) src.as_ptr() => _,
                dst = inout(reg) dst.as_ptr() => _,
                blocks = inout(reg) groups / 4 => _,
                tail = inout(reg) groups % 4 => _,
                out("v0") _, out("v1") _, out("v2") _, out("v3") _,
                options(nostack),
            );
        }
        std::sync::atomic::fence(Acquire);
    }

    // 源和目标均按 4 字节对齐，末尾不足一字的部分仍需保留相邻元素。
    #[inline]
    pub(super) fn copy_aligned(
        &self,
        a: usize,
        from: usize,
        b: usize,
        to: usize,
        bytes: usize,
        width: usize,
    ) {
        let start = a + ARRAY_HEADER_SIZE as usize + from;
        let target = b + ARRAY_HEADER_SIZE as usize + to;
        let end = bytes & !3;
        if end == 4 {
            self.word32(target)
                .store(self.word32(start).load(Acquire), Release);
        } else if end != 0 {
            let src = &self.array_words32(a)[from / 4..(from + end) / 4];
            let dst = &self.array_words32(b)[to / 4..(to + end) / 4];
            Self::copy_aligned_words(src, dst);
        }
        if end < bytes {
            self.copy_segment(start + end, target + end, bytes - end, width, false, false);
        }
    }

    #[inline]
    pub(super) fn copy_words(
        &self,
        a: usize,
        from: usize,
        b: usize,
        to: usize,
        bytes: usize,
        width: usize,
    ) {
        if (from | to) & 3 == 0 {
            self.copy_aligned(a, from, b, to, bytes, width);
        } else {
            self.copy_unaligned(a, from, b, to, bytes, width);
        }
    }

    pub(super) fn copy_unaligned(
        &self,
        a: usize,
        from: usize,
        b: usize,
        to: usize,
        bytes: usize,
        width: usize,
    ) {
        let start = a + ARRAY_HEADER_SIZE as usize + from;
        let target = b + ARRAY_HEADER_SIZE as usize + to;
        let head = (to.wrapping_neg() & 3).min(bytes);
        let end = head + ((bytes - head) & !3);
        let shift = ((from + head) & 3) * 8;
        if head == end {
            self.copy_segment(start, target, bytes, width, false, false);
            return;
        }
        if head != 0 {
            self.copy_segment(start, target, head, width, false, false);
        }
        // 首部补齐后两端可能已经同时对齐，只有仍然错位时才要合并相邻字。
        if shift == 0 {
            self.copy_aligned(a, from + head, b, to + head, bytes - head, width);
            return;
        }
        let src = &self.array_words32(a)[(from + head) / 4..(from + end).div_ceil(4)];
        let dst = &self.array_words32(b)[(to + head) / 4..(to + end) / 4];
        let mut low = src[0].load(Acquire);
        for (x, y) in src[1..].iter().zip(dst) {
            let high = x.load(Acquire);
            y.store((low >> shift) | (high << (32 - shift)), Release);
            low = high;
        }
        if end < bytes {
            self.copy_segment(start + end, target + end, bytes - end, width, false, false);
        }
    }

    // 调用者已确认类型和范围。只有同一数组向右重叠时才需要倒序复制。
    pub(crate) fn copy_array(
        &self,
        src: u32,
        src_pos: usize,
        dst: u32,
        dst_pos: usize,
        len: usize,
    ) {
        if len == 0 || (src == dst && src_pos == dst_pos) {
            return;
        }
        let reverse = src == dst && src_pos < dst_pos && dst_pos < src_pos + len;
        let source = self.location(src);
        let target = self.location(dst);
        let header = self.header_at(source);
        let refs = is_reference_array(header);
        let width = array_width(header) as usize;
        if (source | target) & SPLIT != 0 {
            // 仅在源或目的跨段时重新查表。逆向复制从最后一个字节开始。
            let span = |key, offset| {
                if key & SPLIT == 0 {
                    (key + offset, usize::MAX)
                } else {
                    self.segments.read().unwrap()[&key].span(offset, reverse)
                }
            };
            let header = ARRAY_HEADER_SIZE as usize;
            let mut left = len * width;
            while left != 0 {
                let offset = header
                    + if reverse {
                        left - 1
                    } else {
                        len * width - left
                    };
                let (a, read) = span(source, src_pos * width + offset);
                let (b, write) = span(target, dst_pos * width + offset);
                let count = left.min(read).min(write);
                let back = if reverse { count - 1 } else { 0 };
                self.copy_segment(a - back, b - back, count, width, reverse, refs);
                left -= count;
            }
            return;
        }
        let from = src_pos * width;
        let to = dst_pos * width;
        let bytes = len * width;
        if !refs && width <= 4 && src != dst {
            self.copy_words(source, from, target, to, bytes, width);
            return;
        }
        // 只合并两端对齐的完整字。零散的 byte/char 仍用原来的 CAS 保留相邻元素。
        if width <= 4 && from.is_multiple_of(4) && to.is_multiple_of(4) && bytes.is_multiple_of(4) {
            let source = &self.array_words32(source)[from / 4..(from + bytes) / 4];
            let target = &self.array_words32(target)[to / 4..(to + bytes) / 4];
            let pairs = source.iter().zip(target);
            let copy = |(a, b): (&AtomicU32, &AtomicU32)| {
                if refs {
                    self.store_reference(b, a.load(Acquire));
                } else {
                    b.store(a.load(Acquire), Release);
                }
            };
            if reverse {
                pairs.rev().for_each(copy);
            } else {
                pairs.for_each(copy);
            }
            return;
        }
        if width == 8 {
            let a = source / 8 + 1 + src_pos;
            let b = target / 8 + 1 + dst_pos;
            let source = &self.memory[a..a + len];
            let target = &self.memory[b..b + len];
            for i in 0..len {
                let n = if reverse { len - i - 1 } else { i };
                target[n].store(source[n].load(Acquire), Release);
            }
            return;
        }
        // 未对齐的 byte/char/short 数组也可按目标字批量复制，只有边缘需要 CAS。
        let header = ARRAY_HEADER_SIZE as usize;
        self.copy_segment(
            source + header + from,
            target + header + to,
            bytes,
            width,
            reverse,
            false,
        );
    }
}
