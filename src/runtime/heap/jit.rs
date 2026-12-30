use super::*;
impl Heap {
    // 批量读取两个普通字段。布局和偏移只核对一次，起始位和实际类逐个核对。
    pub(crate) fn jit_field_reader(
        &self,
        space: &Metaspace,
        class: u32,
        a: u32,
        b: u32,
    ) -> Option<FieldReader<'_>> {
        let layout = space.classes.get(class as usize)?;
        if !layout.wide_offsets.is_empty()
            || !(a | b).is_multiple_of(4)
            || a.max(b).checked_add(4)? > layout.instance_size
        {
            return None;
        }
        let size = instance_bytes(layout) as usize;
        let tag = class_bits(class);
        let index = |offset| (OBJECT_HEADER_SIZE + offset) as usize / 4;
        let (a, b) = (index(a), index(b));
        Some(FieldReader {
            heap: self,
            tag,
            size,
            a,
            b,
        })
    }

    pub(crate) fn jit_reference_length(&self, id: u32, class: u32) -> Option<u32> {
        (self.contiguous(id) && self.header(id) == reference_array_tag(class))
            .then(|| self.get_array_length(id))
    }

    // 在尚未发布的新数组内填写引用。闭包只能读旧表、写新表，失败时旧表保持原样。
    pub(crate) fn jit_grow_references(
        &mut self,
        space: &Metaspace,
        old: u32,
        class: u32,
        n: u32,
        fill: impl FnOnce(&Heap, &[AtomicU32], &[AtomicU32]) -> bool,
    ) -> Option<u32> {
        let len = n.checked_mul(2)?;
        let tag = reference_array_tag(class);
        if !self.contiguous(old) || self.header(old) != tag || self.get_array_length(old) != n {
            return None;
        }
        let mut alloc = self.jit_alloc(space);
        let id = alloc.allocate_array(len, 4).ok()?;
        let start = alloc.pending_entry;
        let heap = &*alloc.heap;
        let src = &heap.array_words32(decode(old))[..n as usize];
        // SAFETY: jit_alloc 只预留连续空间。新数组的头和元素全部是 32 位槽。
        let words = unsafe { heap.narrow_words(start, array_bytes(len, 4) as usize) };
        let dst = &words[2..];
        if !fill(heap, src, dst) {
            // 尚未发布起始位，清除长度和已填的引用后即可复用。大数组可能跨区域。
            for slot in words {
                slot.store(0, Relaxed);
            }
            heap.starts.reserve(start, heap.local.cursor - 8);
            alloc.heap.local.cursor = start;
            return None;
        }
        // 新对象在标记期被直接标为存活，先保护预填的子引用。
        if let Some(gc) = heap.concurrent().filter(|gc| gc.marker.is_active()) {
            for slot in dst {
                gc.marker.protect(slot.load(Relaxed));
            }
            for slot in src {
                heap.store_reference(slot, 0);
            }
        } else {
            std::sync::atomic::fence(Release);
            for slot in src {
                slot.store(0, Relaxed);
            }
        }
        // jit_alloc 不会触发 GC，预留成功后不会再分配。
        debug_assert!(!alloc.full);
        alloc.publish(id, tag);
        Some(id as u32)
    }
}
