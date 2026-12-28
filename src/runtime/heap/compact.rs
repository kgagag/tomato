//! STW 压缩。每个 1 MiB 区域只记录搬迁距离变化的位置，回收结束就释放。
//! 先修正所有引用再复制，目标总在源地址之前或原地，允许重叠。
use super::{regions::REGION, *};

pub(crate) struct Forwarding {
    regions: Vec<Vec<(u32, u32)>>,
}

impl Forwarding {
    pub(crate) fn is_empty(&self) -> bool {
        self.regions.iter().all(Vec::is_empty)
    }

    fn record(&mut self, id: u32, dest: usize) {
        let changes = &mut self.regions[decode(id) / REGION];
        let delta = id - encode(dest);
        if changes.last().map_or(0, |p| p.1) != delta {
            changes.push((id, delta));
        }
    }

    #[inline]
    pub(crate) fn get(&self, id: u32) -> u32 {
        if id == 0 {
            return 0;
        }
        let changes = &self.regions[decode(id) / REGION];
        // 整段存活对象一起前移时，通常只有一段距离，不必二分查找。
        if let Some(&(start, delta)) = changes.last() {
            if id >= start {
                return id - delta;
            }
        }
        let i = changes.partition_point(|p| p.0 <= id);
        if i == 0 {
            id
        } else {
            id - changes[i - 1].1
        }
    }
}

impl Heap {
    // I/O 可能还在 Rust 栈上持有描述符。只固定已被标记的对象，不延长其寿命。
    fn pin_handles(&self, pins: &Bitmap) {
        let pin = |id: &u32| {
            pins.insert(*id as usize);
        };
        self.files.lock().unwrap().keys().for_each(pin);
        self.archives.lock().unwrap().keys().for_each(pin);
        self.zip_streams.lock().unwrap().keys().for_each(pin);
        self.sockets.lock().unwrap().keys().for_each(pin);
        #[cfg(unix)]
        self.channels.lock().unwrap().pin_owners(pin);
    }

    fn fix_handles(&self, map: &Forwarding) {
        for id in self.str_pool.lock().unwrap().values_mut() {
            *id = map.get(*id);
        }
        let mut components = self.unresolved_components.lock().unwrap();
        if !components.is_empty() {
            *components = components
                .drain()
                .map(|(id, name)| (map.get(id), name))
                .collect();
        }
        let mut moved = Vec::new();
        for shard in &self.hashes {
            let mut table = shard.lock().unwrap();
            table.retain(|&id, hash| {
                let dest = map.get(id);
                if dest == id {
                    return true;
                }
                moved.push((dest, *hash));
                false
            });
        }
        for (id, hash) in moved {
            self.hashes[id as usize % self.hashes.len()]
                .lock()
                .unwrap()
                .insert(id, hash);
        }
    }

    fn fix_fields(&self, pos: usize, tag: u32, fields: &HashMap<u32, GcFields>, map: &Forwarding) {
        let fix = |slot: &AtomicU32| {
            let old = slot.load(Relaxed);
            if old != 0 {
                let new = map.get(old);
                if new != old {
                    slot.store(new, Relaxed);
                }
            }
        };
        if is_reference_array(tag) {
            let len = self.word32(pos + 4).load(Relaxed) as usize;
            for slot in &self.array_words32(pos)[..len] {
                fix(slot);
            }
        } else if tag & SHAPE_MASK == 0 {
            for &offset in &fields[&(tag >> CLASS_SHIFT)].offsets {
                fix(self.word32(pos + (OBJECT_HEADER_SIZE + offset) as usize));
            }
        }
    }

    pub(crate) fn compact(
        &self,
        marked: &Bitmap,
        pins: &Bitmap,
        fields: &HashMap<u32, GcFields>,
    ) -> Forwarding {
        let mut pool = self.pool.lock().unwrap();
        let end = pool.high_water / 8 + 1;
        self.clean_handles(|id| marked.contains(id as usize));
        self.pin_handles(pins);
        let mut map = Forwarding {
            regions: vec![Vec::new(); pool.high_water.div_ceil(REGION)],
        };
        // 只处理存活对象。首个已分配对象之前的空间无需再清零。
        let first = self.starts.iter(end).next().map_or(pool.high_water, decode);
        self.starts.retain(end, marked);
        let mut cursor = 0;
        let mut used = 0;
        pool.blocks = FreeList::default();
        let mut largest_hole = 0;
        for id in self.starts.iter(end) {
            let pos = decode(id);
            let size = self.allocation_bytes(pos, self.header_at(pos), fields);
            used += size;
            if pins.contains(id as usize) {
                let gap = pos - cursor;
                pool.blocks.release(cursor, gap);
                largest_hole = pool.blocks.largest();
                cursor = pos;
            } else if size <= largest_hole {
                // 小洞装不下后面的大对象时，避免对每个对象都搜索一次空闲表。
                if let Some((hole, _)) = pool.blocks.take(size, size) {
                    largest_hole = pool.blocks.largest();
                    map.record(id, hole);
                    continue;
                }
            }
            map.record(id, cursor);
            cursor += size;
        }
        pool.blocks.release(cursor, (self.limit & !7) - cursor);
        // 即使有死亡对象，只要存活对象都在原位，就不用遍历它们的每个引用。
        if !map.is_empty() {
            self.relocate(&map, end, fields);
        }
        // 所有搬迁完成后只清最终的空洞和尾部，避免逐个解析死对象的类和大小。
        for range in pool.blocks.ranges() {
            let start = range.start.max(first) / 8;
            let end = range.end.min(pool.high_water) / 8;
            if start < end {
                for word in &self.memory[start..end] {
                    word.store(0, Relaxed);
                }
                self.wide.remove_range(start, end);
            }
        }
        self.starts.trim(cursor / 8 + 1);
        pool.used = used;
        pool.high_water = cursor;
        pool.free_after_gc = pool.blocks.largest();
        self.collections.fetch_add(1, Release);
        map
    }

    fn relocate(&self, map: &Forwarding, end: usize, fields: &HashMap<u32, GcFields>) {
        self.fix_handles(map);
        // 只向低地址写。迭代器在进入一个位图字时就取了快照，不会重访新位置。
        for id in self.starts.iter(end) {
            let pos = decode(id);
            let tag = self.header_at(pos);
            self.fix_fields(pos, tag, fields, map);
            let new = map.get(id);
            if id == new {
                continue;
            }
            let dest = decode(new);
            let size = self.allocation_bytes(pos, tag, fields);
            for i in 0..size / 8 {
                let src = pos / 8 + i;
                let dst = dest / 8 + i;
                self.memory[dst].store(self.memory[src].load(Relaxed), Relaxed);
                if self.wide.contains(src) {
                    self.wide.insert(dst);
                } else if self.wide.contains(dst) {
                    self.wide.remove(dst);
                }
            }
            self.starts.reserve(dest, dest);
            self.starts.publish(new);
            self.starts.remove(id);
        }
    }
}
