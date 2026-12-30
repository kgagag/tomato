use super::*;
impl Heap {
    // System.gc 在 Java 调用边界，可以直接改写发起线程的栈。分配中途则固定借出的根。
    pub(crate) fn collect_stack(
        &mut self,
        stack: &mut [StackFrame],
        space: &Metaspace,
    ) -> Result<(), Throwable> {
        if self.concurrent().is_some() {
            return self.alloc(stack, space).collect();
        }
        let request = self.full_request(Some(&space.classes), None);
        self.roots.pause_slots(stack, None, request).0
    }

    pub(super) fn full_request(
        &self,
        classes: Option<&Classes>,
        allocation: Option<usize>,
    ) -> impl FnOnce() -> Result<(), Throwable> + use<> {
        let heap = self.fork();
        let epoch = heap.collection_count();
        let shared = heap.shared.clone();
        let classes = classes.map(Classes::share);
        move || {
            let mut worker = shared.collector.lock().unwrap();
            // 其他线程已完成一轮 GC 时复用结果。但若它只执行了 System.gc()，
            // 保留的软引用仍可能挡住这次分配，必须按内存压力再收一次。
            if heap.collection_count() == epoch
                || allocation.is_some_and(|bytes| heap.free_bytes() < bytes)
            {
                if worker.is_none() {
                    *worker = Some(Collector::start().map_err(|e| {
                        JvmError::out_of_memory(
                            heap.capacity() as u64,
                            0,
                            format!("Cannot start GC: {e}"),
                        )
                    })?);
                }
                worker
                    .as_ref()
                    .unwrap()
                    .collect(heap, classes, allocation.is_some());
            }
            Ok(())
        }
    }
}

impl Allocator<'_> {
    pub(crate) fn collect(&mut self) -> Result<(), Throwable> {
        self.collect_for(None)
    }

    // None 表示显式 GC，Some 表示堆已满或有分配在等待空间。
    pub(super) fn collect_for(&mut self, allocation: Option<usize>) -> Result<(), Throwable> {
        if self.heap.concurrent().is_some() {
            self.heap.release_tlab();
            let heap = &self.heap;
            let classes = self.classes.map(Classes::share).unwrap_or_default();
            let thread = std::thread::current().id();
            if let Some(bytes) = allocation {
                let mut pool = heap.pool.lock().unwrap();
                pool.waiting.push(AllocationRequest {
                    thread,
                    bytes,
                    reserved: false,
                });
                pool.grant_waiters(heap.limit);
            }
            heap.roots.pause(self.stack, || {
                heap.concurrent()
                    .unwrap()
                    .wait(heap, &classes, allocation.is_some());
            });
            if allocation.is_some() {
                let mut pool = heap.pool.lock().unwrap();
                let index = pool
                    .waiting
                    .iter()
                    .position(|w| w.thread == thread)
                    .unwrap();
                self.reservation = pool.waiting.remove(index).reserved;
            }
            return Ok(());
        }
        let request = self.heap.full_request(self.classes, allocation);
        self.heap.roots.pause(self.stack, request)
    }

    // 已经计入 used 的预留区不再重复扣除容量。
    pub(super) fn reserve(&mut self, bytes: usize) -> Option<usize> {
        let heap = &mut self.heap;
        if std::mem::take(&mut self.reservation) {
            self.pending_entry = heap.claim_reserved(bytes);
            return Some(encode(self.pending_entry & !SPLIT) as usize);
        }
        let epoch = heap.tlab_epoch();
        let shared = &heap.shared;
        let local = &mut heap.local;
        let gc = heap.roots.world.concurrent.get();
        if local.epoch != epoch {
            *local = Tlab {
                epoch,
                ..Default::default()
            };
        }
        if local.end - local.cursor >= bytes {
            self.pending_entry = local.cursor;
            local.cursor += bytes;
            return Some(encode(self.pending_entry) as usize);
        }
        let mut pool = shared.pool.lock().unwrap();
        let limit = shared.limit & !7;
        let chunk = (limit / 128).clamp(8, 16384) & !7;
        let tail = local.end - local.cursor;
        if tail != 0 {
            pool.blocks.release(local.cursor, tail);
            pool.used -= tail;
            local.cursor = local.end;
        }
        let free = limit - pool.used;
        if bytes > free || !self.allow_gc && bytes == free {
            return None;
        }
        let preferred = if bytes > chunk / 2 || free <= chunk * 2 {
            bytes
        } else {
            chunk
        };
        let block = pool.blocks.take(bytes, preferred.min(free));
        if let Some((pos, reserved)) = block {
            pool.used += reserved;
            pool.high_water = pool.high_water.max(pos + reserved);
            shared.starts.reserve(
                pos,
                if reserved == bytes {
                    pos
                } else {
                    pos + reserved - 8
                },
            );
            local.cursor = pos + bytes;
            local.end = pos + reserved;
            self.pending_entry = pos;
            self.full = gc.is_none() && pool.used == shared.limit;
        } else if gc.is_some() && self.allow_gc {
            // JIT 会复用刚分配的对象地址。没有连续空间时，在分配前回到解释器，
            // 由它处理分段分配。已有的分段对象仍按原规则访问。
            pool.used += bytes;
            drop(pool);
            self.pending_entry = heap.claim_reserved(bytes);
            return Some(encode(self.pending_entry & !SPLIT) as usize);
        } else {
            return None;
        }
        let used = pool.used;
        drop(pool);
        if let (Some(gc), Some(classes)) = (gc, self.classes) {
            gc.trigger(heap, classes, used);
        }
        Some(encode(self.pending_entry) as usize)
    }

    pub(super) fn malloc(&mut self, bytes: usize) -> Result<usize, Throwable> {
        if let Some(id) = self.reserve(bytes) {
            return Ok(id);
        }
        while self.allow_gc && bytes <= self.heap.capacity() {
            self.collect_for(Some(bytes))?;
            if let Some(id) = self.reserve(bytes) {
                return Ok(id);
            }
            // 并发清扫按空闲总量给等待者预留空间，耗尽时不退回压缩。
            // Full GC 则要区分压缩后仍然不足和其他线程抢先分配。
            if self.heap.concurrent().is_some()
                || self.heap.pool.lock().unwrap().free_after_gc < bytes
            {
                break;
            }
        }
        Err(
            JvmError::out_of_memory(self.heap.capacity() as u64, bytes as u64, "Java heap space")
                .into(),
        )
    }

    pub(super) fn publish(&mut self, id: usize, tag: u32) {
        let start = self.pending_entry & !SPLIT;
        self.heap.word32(start).store(tag, Relaxed);
        // 宽度、数组元素类和对象头全部就绪，并保护本轮新对象后才发布地址。
        self.heap.register_new(id as u32, 0, 1);
        self.heap.starts.publish(id as u32);
        if self.heap.roots.depth != 0 || self.full {
            self.heap.roots.temporary.push(id as u32);
        }
    }

    pub(super) fn allocated(&mut self, id: usize, tag: u32) -> Result<usize, Throwable> {
        self.publish(id, tag);
        if self.full {
            self.full = false;
            let result = self.collect_for(Some(0));
            if self.heap.roots.depth == 0 {
                self.heap.roots.temporary.pop();
            }
            result?;
        }
        Ok(id)
    }

    pub(crate) fn object(&mut self, class_id: usize) -> Result<usize, Throwable> {
        self.create_object(&self.classes.unwrap()[class_id])
    }

    pub(super) fn create_object(&mut self, class: &Class) -> Result<usize, Throwable> {
        if self.classes.is_none() {
            self.heap.register_class(class);
        }
        let id = self.malloc(instance_bytes(class) as usize)?;
        for &offset in &class.wide_offsets {
            let pos = self
                .heap
                .position(self.pending_entry, (OBJECT_HEADER_SIZE + offset) as usize);
            assert!(pos.is_multiple_of(8));
            self.heap.wide.insert(pos / 8);
        }
        self.allocated(id, class_bits(class.id as u32))
    }

    pub(crate) fn clone_instance(&mut self, id: u32, class: &Class) -> Result<usize, Throwable> {
        let copy = self.create_object(class)?;
        let from = self.heap.location(id);
        let to = self.heap.location(copy as u32);
        let mut i = 0;
        let layout = self
            .heap
            .concurrent()
            .map(|_| self.heap.fields.lock().unwrap()[&(class.id as u32)].clone());
        while i < class.instance_size as usize {
            if layout
                .as_ref()
                .is_some_and(|l| l.offsets.contains(&(i as u32)))
            {
                let value = self.heap.get_field_ptr(id, i as u32).unwrap_or(0);
                self.heap.put_field_reference(copy as u32, i as u32, value);
                i += 4;
                continue;
            }
            let src = self.heap.position(from, OBJECT_HEADER_SIZE as usize + i);
            let dst = self.heap.position(to, OBJECT_HEADER_SIZE as usize + i);
            let width = if self.heap.wide.contains(src / 8) {
                8
            } else {
                4
            };
            let bits = self.heap.read(src, width);
            self.heap.write(dst, width, bits);
            i += width;
        }
        Ok(copy)
    }
    pub(super) fn allocate_array(&mut self, len: u32, width: u32) -> Result<usize, Throwable> {
        let aligned = array_bytes(len, width);
        let id = self.malloc(aligned as usize)?;
        let start = self.pending_entry & !SPLIT;
        self.heap.word32(start + 4).store(len, Relaxed);
        Ok(id)
    }

    pub(crate) fn basic_array(
        &mut self,
        atype: u8,
        len: u32,
        dimension: u8,
    ) -> Result<usize, Throwable> {
        let size = primitive_width(atype);
        assert_eq!(dimension, 1);
        let id = self.allocate_array(len, size)?;
        if size == 8 {
            let key = self.pending_entry;
            let mut skip = 1; // 首块的前 8 字节是两个 32 位头部单元。
            let mut set_wide = |start: usize, size: usize| {
                self.heap
                    .wide
                    .insert_range(start / 8 + skip, (start + size) / 8);
                skip = 0;
            };
            if key & SPLIT == 0 {
                set_wide(key, array_bytes(len, size) as usize);
            } else {
                for (start, len) in self.heap.segments.read().unwrap()[&key].blocks() {
                    set_wide(start, len);
                }
            }
        }
        self.allocated(id, u32::from(atype))
    }

    pub(crate) fn reference_array(
        &mut self,
        class_id: u32,
        len: u32,
        dimension: u8,
        atype: u8,
    ) -> Result<usize, Throwable> {
        let tag = if dimension == 1 {
            assert_eq!(atype, 12);
            reference_array_tag(class_id)
        } else {
            let layout = ((atype == 12).then_some(class_id), atype, dimension);
            let mut types = self.heap.array_types.lock().unwrap();
            let index = types.iter().position(|x| *x == layout).unwrap_or_else(|| {
                types.push(layout);
                types.len() - 1
            });
            class_bits(index as u32) | MULTI
        };
        let id = self.allocate_array(len, 4)?;
        self.allocated(id, tag)
    }
}
