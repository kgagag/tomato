use super::*;
impl Heap {
    // 覆盖前保护旧值和新值。CAS 失败说明另一个线程抢先写入，必须重新保护实际旧值。
    pub(crate) fn store_reference(&self, slot: &AtomicU32, value: u32) {
        if let Some(gc) = self.concurrent() {
            if gc.marker.is_active() {
                gc.marker.protect(value);
                let mut old = slot.load(SeqCst);
                loop {
                    gc.marker.protect(old);
                    match slot.compare_exchange(old, value, SeqCst, SeqCst) {
                        Ok(_) => return,
                        Err(seen) => old = seen,
                    }
                }
            }
        }
        slot.store(value, SeqCst);
    }

    // JIT 已验证这个地址是连续对象或数组的引用槽。沿用堆内宽度检查和覆盖屏障。
    pub(crate) fn jit_store_reference(&self, address: usize, value: u32) {
        let offset = address - self.memory.as_ptr() as usize;
        self.store_reference(self.word32(offset), value);
    }

    // JIT 已验证连续布局、数组类型和范围。取一次视图，对每个旧值执行同一写屏障。
    pub(crate) fn store_refs(&self, id: u32, index: u32, first: u32, stride: u32, count: u32) {
        let words = self.array_words32(self.location(id));
        for (n, slot) in words[index as usize..(index + count) as usize]
            .iter()
            .enumerate()
        {
            self.store_reference(slot, first + n as u32 * stride);
        }
    }
}
