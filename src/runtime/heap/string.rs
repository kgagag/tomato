use super::*;
impl Heap {
    // 连续分配一个 String 和它的 char[]。只有本线程的分配区
    // 能装下两者时才提交，不补充 TLAB，也不触发 GC。
    pub(crate) fn try_string_pair(
        &mut self,
        class: &Class,
        value: u32,
        len: u32,
        fill: impl FnOnce(&Heap, u32),
    ) -> Option<u32> {
        let bytes = usize::try_from(array_bytes(len, 2)).ok()?;
        let total = bytes + instance_bytes(class) as usize;
        if !class.wide_offsets.is_empty() {
            return None;
        }
        debug_assert!(value.is_multiple_of(4) && value + 4 <= class.instance_size);
        let start = self.try_local(total)?;
        let array_id = encode(start);
        let id = encode(start + bytes);
        let object = start + bytes;
        self.word32(start).store(5, Relaxed);
        self.word32(start + 4).store(len, Relaxed);
        // 复制操作按引用访问数组。写完全部内容后才发布引用它的 String。
        self.register_new(array_id, id - array_id, 2);
        self.starts.publish(array_id);
        fill(self, array_id);
        self.word32(object)
            .store(class_bits(class.id as u32), Relaxed);
        self.word32(object + (OBJECT_HEADER_SIZE + value) as usize)
            .store(array_id, Relaxed);
        self.starts.publish(id);
        if self.roots.depth != 0 {
            self.roots.temporary.extend([array_id, id]);
        }
        Some(id)
    }

    // 只从左到右填充新 char[]，奇数起点保留前一段末尾的字符。
    pub(crate) fn init_chars(&self, id: u32, offset: usize, mut units: &[u16]) {
        let start = self.location(id);
        debug_assert!(offset + units.len() <= self.char_array(id).unwrap().len);
        if start & SPLIT != 0 {
            for (i, &unit) in units.iter().enumerate() {
                self.put_basic_array_element(id, offset + i, unit.into());
            }
            return;
        }
        let words = self.array_words32(start);
        if offset % 2 == 1 && !units.is_empty() {
            let word = &words[offset / 2];
            let low = word.load(Relaxed) & 0xffff;
            word.store(low | (u32::from(units[0]) << 16), Relaxed);
            units = &units[1..];
        }
        let words = &words[offset.div_ceil(2)..];
        for (word, pair) in words.iter().zip(units.chunks_exact(2)) {
            word.store(u32::from(pair[0]) | (u32::from(pair[1]) << 16), Relaxed);
        }
        if units.len() % 2 == 1 {
            words[units.len() / 2].store(u32::from(units[units.len() - 1]), Relaxed);
        }
    }

    #[inline]
    pub(crate) fn char_array(&self, id: u32) -> Option<Chars<'_>> {
        let start = self.location(id);
        let header = start & !SPLIT;
        if self.word32(header).load(Relaxed) != (5) {
            return None;
        }
        Some(Chars {
            heap: self,
            start,
            len: self.word32(header + 4).load(Relaxed) as usize,
        })
    }
}
