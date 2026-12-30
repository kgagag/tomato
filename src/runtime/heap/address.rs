use super::*;
impl Heap {
    #[inline]
    pub(crate) fn address(&self, id: usize) -> usize {
        decode(id as u32)
    }

    #[inline]
    pub(super) fn location(&self, id: u32) -> usize {
        let pos = decode(id);
        if self.concurrent().is_some() && self.split.contains(id as usize) {
            pos | SPLIT
        } else {
            pos
        }
    }

    #[inline]
    pub(super) fn position(&self, key: usize, offset: usize) -> usize {
        if key & SPLIT == 0 {
            key + offset
        } else {
            self.segments.read().unwrap()[&key].position(offset)
        }
    }

    #[inline]
    pub(super) fn at(&self, id: u32, offset: usize) -> usize {
        self.position(self.location(id), offset)
    }

    // 数据布局在对象发布前确定。两种原子访问绝不同时覆盖同一段内存。
    #[inline]
    pub(super) fn word32(&self, pos: usize) -> &AtomicU32 {
        assert!(!self.wide.contains(pos / 8));
        let base = self.memory[pos / 8].as_ptr().cast::<u32>();
        // SAFETY: base 按 8 字节对齐，选择其中一个 4 字节单元。上面的宽度检查
        // 排除了 long 和 double。对象不可达并且清理完成后才能复用这段内存。
        unsafe { AtomicU32::from_ptr(base.add((pos / 4) & 1)) }
    }
    #[inline]
    pub(super) fn word64(&self, pos: usize) -> &AtomicU64 {
        assert!(pos.is_multiple_of(8) && self.wide.contains(pos / 8));
        &self.memory[pos / 8]
    }

    #[inline]
    pub(super) fn read(&self, pos: usize, width: usize) -> u64 {
        if width == 8 {
            return self.word64(pos).load(SeqCst);
        }
        let word = self.word32(pos).load(SeqCst);
        ((word >> ((pos & 3) * 8)) & (u32::MAX >> (32 - width * 8))) as u64
    }

    #[inline]
    pub(super) fn write(&self, pos: usize, width: usize, value: u64) {
        if width == 8 {
            self.word64(pos).store(value, SeqCst);
        } else if width == 4 {
            self.word32(pos).store(value as u32, SeqCst);
        } else {
            let shift = (pos & 3) * 8;
            let mask = (u32::MAX >> (32 - width * 8)) << shift;
            let _ = self.word32(pos).fetch_update(SeqCst, SeqCst, |old| {
                Some((old & !mask) | (((value as u32) << shift) & mask))
            });
        }
    }

    pub(crate) fn compare_exchange(
        &self,
        id: u32,
        offset: usize,
        width: usize,
        old: u64,
        new: u64,
    ) -> bool {
        let pos = self.at(id, offset);
        if width == 8 {
            self.word64(pos)
                .compare_exchange(old, new, SeqCst, SeqCst)
                .is_ok()
        } else {
            self.word32(pos)
                .compare_exchange(old as u32, new as u32, SeqCst, SeqCst)
                .is_ok()
        }
    }
}
