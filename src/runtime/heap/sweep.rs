use super::*;
impl Heap {
    // 类的实例大小只记一次。数组大小由不会变化的类型和长度决定。
    pub(super) fn allocation_bytes(
        &self,
        start: usize,
        tag: u32,
        fields: &HashMap<u32, GcFields>,
    ) -> usize {
        if tag & SHAPE_MASK == 0 {
            fields[&(tag >> CLASS_SHIFT)].bytes as usize
        } else {
            let len = self.word32(start + 4).load(Relaxed);
            array_bytes(len, array_width(tag)) as usize
        }
    }

    pub(super) fn clean_handles(&self, live: impl Fn(u32) -> bool) {
        for shard in &self.hashes {
            shard.lock().unwrap().retain(|&id, _| live(id));
        }
        self.str_pool.lock().unwrap().retain(|_, id| live(*id));
        self.unresolved_components
            .lock()
            .unwrap()
            .retain(|&id, _| live(id));
        self.files.lock().unwrap().retain(|&id, _| live(id));
        self.archives.lock().unwrap().retain(|&id, _| live(id));
        self.zip_streams.lock().unwrap().retain(|&id, _| live(id));
        self.sockets.lock().unwrap().retain(|&id, _| live(id));
        #[cfg(unix)]
        self.channels.lock().unwrap().collect(live);
    }

    // 调用时已按总大小扣过账，其他线程不会挤占这份容量。
    // 每次只从共享池取一块，不在持锁时遍历所有空洞或构造整张段表。
    pub(super) fn claim_reserved(&self, bytes: usize) -> usize {
        let take = |bytes| {
            let mut pool = self.pool.lock().unwrap();
            let (start, len) = pool.blocks.take_part(bytes);
            pool.high_water = pool.high_water.max(start + len);
            (start, len)
        };
        let (first, len) = take(bytes);
        self.starts.reserve(first, first);
        if len == bytes {
            return first;
        }
        let mut parts = Segments::default();
        parts.push(first, len);
        let mut remaining = bytes - len;
        while remaining > 0 {
            let (start, len) = take(remaining);
            parts.push(start, len);
            remaining -= len;
        }
        if self.trace_gc {
            eprintln!(
                "[Concurrent allocation] bytes={bytes}, segments={}",
                parts.blocks().count()
            );
        }
        let key = first | SPLIT;
        // 在发布起始位之前计数。计数为零时 JIT 可以省去逐对象查分段表。
        self.split_count.fetch_add(1, Release);
        self.split.insert(encode(first) as usize);
        self.segments.write().unwrap().insert(key, parts);
        key
    }

    pub(super) fn release_batch(&self, retired: &mut Vec<(usize, usize)>) {
        let mut pool = self.pool.lock().unwrap();
        for (start, size) in retired.drain(..) {
            pool.blocks.release(start, size);
            pool.used -= size;
        }
        pool.grant_waiters(self.limit);
    }

    // 先清除以引用为键的弱表和宿主资源，再归还物理块，以免复用地址时串用旧状态。
    pub(crate) fn sweep(
        &self,
        end: usize,
        fields: &HashMap<u32, GcFields>,
        live: impl Fn(u32) -> bool,
    ) -> usize {
        self.clean_handles(&live);
        let mut freed = 0;
        let mut retired: Vec<(usize, usize)> = Vec::with_capacity(128);
        let mut pending = 0;
        // 同类实例的大小固定。数组长度仍逐个读取。
        let mut layout = None;
        for id in self.starts.iter(end) {
            if live(id) {
                continue;
            }
            let key = self.location(id);
            let tag = self.header_at(key);
            let size = match layout {
                Some((last, size)) if tag == last => size,
                _ => {
                    let size = self.allocation_bytes(key & !SPLIT, tag, fields);
                    if tag & SHAPE_MASK == 0 {
                        layout = Some((tag, size));
                    }
                    size
                }
            };
            self.starts.remove(id);
            if key & SPLIT != 0 {
                self.split.remove(id as usize);
                self.split_count.fetch_sub(1, Release);
            }
            let parts =
                (key & SPLIT != 0).then(|| self.segments.write().unwrap().remove(&key).unwrap());
            let single = (parts.is_none()).then_some((key, size));
            let blocks = single
                .into_iter()
                .chain(parts.iter().flat_map(Segments::blocks));

            for (start, len) in blocks {
                // 清零在分配池锁外完成，保留原来的原子访问宽度。
                for i in start / 8..(start + len) / 8 {
                    if self.wide.contains(i) {
                        self.memory[i].store(0, Relaxed);
                        self.wide.remove(i);
                    } else {
                        self.word32(i * 8).store(0, Relaxed);
                        self.word32(i * 8 + 4).store(0, Relaxed);
                    }
                }
                // 按物理地址清扫，先合并相邻空间，避免为每个小对象更新两棵空闲树。
                // 定期归还可用空间，让分配线程不必等待整段清扫完成。
                match retired.last_mut() {
                    Some((prev, bytes)) if *prev + *bytes == start => *bytes += len,
                    _ => retired.push((start, len)),
                }
                pending += len;
                if retired.len() == 128 || pending >= 64 * 1024 {
                    self.release_batch(&mut retired);
                    pending = 0;
                }
            }

            freed += size;
        }
        if !retired.is_empty() {
            self.release_batch(&mut retired);
        }
        self.collections.fetch_add(1, Release);
        freed
    }
}
