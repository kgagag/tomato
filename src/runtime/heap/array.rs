use super::*;
impl Heap {
    #[inline]
    pub(super) fn header(&self, id: u32) -> u32 {
        self.header_at(self.location(id))
    }

    #[inline]
    pub(super) fn header_at(&self, key: usize) -> u32 {
        let start = key & !SPLIT;
        debug_assert!(start.is_multiple_of(8) && !self.wide.contains(start / 8));
        let base = self.memory[start / 8].as_ptr();
        // SAFETY: 解码后的偏移指向 8 字节对齐的对象开头，首字固定为 32 位对象头。
        // 宽字段只可能位于头部之后，只访问第一个 u32，与分配时的原子写同宽。
        unsafe { AtomicU32::from_ptr(base.cast()).load(Relaxed) }
    }

    #[inline]
    pub(crate) fn instance_class(&self, id: u32) -> Option<u32> {
        let tag = self.header(id);
        (tag & SHAPE_MASK == 0).then_some(tag >> CLASS_SHIFT)
    }

    // GC 只需区分实例、基本类型数组和引用数组，不必解析多维数组的元素类。
    pub(crate) fn trace_array_or_class(&self, id: u32, mut visit: impl FnMut(u32)) -> Option<u32> {
        let key = self.location(id);
        let tag = self.header_at(key);
        if tag & SHAPE_MASK == 0 {
            return Some(tag >> CLASS_SHIFT);
        }
        if is_reference_array(tag) {
            let length = self.word32((key & !SPLIT) + 4).load(Relaxed) as usize;
            if key & SPLIT == 0 {
                for slot in &self.array_words32(key)[..length] {
                    let child = slot.load(SeqCst);
                    if child != 0 {
                        visit(child);
                    }
                }
            } else {
                for i in 0..length {
                    if let Some(child) = self.get_reference_array_element(id, i) {
                        visit(child as u32);
                    }
                }
            }
        }
        None
    }

    pub fn is_array(&self, id: usize) -> bool {
        self.header(id as u32) & SHAPE_MASK != 0
    }
    pub fn get_class(&self, id: u32) -> u32 {
        self.header(id) >> CLASS_SHIFT
    }
    pub fn get_object_class_id(&self, id: usize) -> Result<u32, Throwable> {
        self.instance_class(id as u32).ok_or_else(|| {
            Exception::IllegalArgumentException("Expected a non-array object".into()).into()
        })
    }
    pub fn get_array_length(&self, id: u32) -> u32 {
        self.word32(self.address(id as usize) + 4).load(Relaxed)
    }
    pub fn get_array_info(&self, id: u32) -> (Option<u32>, u8, u8) {
        let tag = self.header(id);
        match tag & SHAPE_MASK {
            12 => (Some(tag >> CLASS_SHIFT), 12, 1),
            UNRESOLVED_TYPE => (Some(UNRESOLVED_COMPONENT), 12, 1),
            MULTI => self.array_types.lock().unwrap()[(tag >> CLASS_SHIFT) as usize],
            atype => (None, atype as u8, 1),
        }
    }

    // 多维数组布局只追加，编号在本 VM 内不变。JIT 只查询已经登记的布局。
    pub(crate) fn outer_array_tag(&self, class: u32, atype: u8, rank: u8) -> Option<u32> {
        if atype == 12 && class == UNRESOLVED_COMPONENT {
            return None;
        }
        let layout = ((atype == 12).then_some(class), atype, rank.checked_add(1)?);
        let types = self.array_types.lock().unwrap();
        let index = types.iter().position(|x| *x == layout)?;
        Some(class_bits(index as u32) | MULTI)
    }

    pub(crate) fn unresolved_component(&self, id: u32) -> Result<String, Throwable> {
        self.unresolved_components
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or_else(|| JvmError::class_format("array", "Missing component type", None).into())
    }

    // 在一次数组操作内只解析一次数组引用。跨段数组保留段表标志。
    #[inline]
    pub(crate) fn array_view(&self, id: u32) -> Option<ArrayView<'_>> {
        let key = self.location(id);
        let tag = self.header_at(key);
        if tag & SHAPE_MASK == 0 {
            return None;
        }
        let len = self.word32((key & !SPLIT) + 4).load(Relaxed);
        let kind = if is_reference_array(tag) {
            12
        } else {
            tag as u8
        };
        Some(ArrayView {
            heap: self,
            id,
            key,
            len,
            kind,
        })
    }

    pub fn put_basic_array_element(&self, id: u32, index: usize, value: u64) {
        let key = self.location(id);
        let width = primitive_width(self.header_at(key) as u8) as usize;
        self.write(
            self.position(key, ARRAY_HEADER_SIZE as usize + index * width),
            width,
            value,
        );
    }
    pub fn get_basic_array_element(&self, id: u32, index: usize) -> (u8, Option<u64>) {
        let key = self.location(id);
        let kind = self.header_at(key) as u8;
        let width = primitive_width(kind) as usize;
        (
            kind,
            Some(self.read(
                self.position(key, ARRAY_HEADER_SIZE as usize + index * width),
                width,
            )),
        )
    }
}
