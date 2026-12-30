use super::*;
impl Heap {
    pub fn get_field_ptr(&self, id: u32, offset: u32) -> Option<u32> {
        if let Some(gc) = self.concurrent() {
            // 偏移只能快速排除，普通对象也可能在同一偏移存放强引用。
            if gc.marker.is_active()
                && gc.marker.referent.get() == Some(&offset)
                && self.is_reference_object(id)
            {
                return gc.marker.weak_read(|| self.raw_reference(id, offset));
            }
        }
        self.raw_reference(id, offset)
    }

    pub(super) fn is_reference_object(&self, id: u32) -> bool {
        let Some(class) = self.instance_class(id) else {
            return false;
        };
        self.fields
            .lock()
            .unwrap()
            .get(&class)
            .is_some_and(|layout| !matches!(layout.kind, ReferenceKind::Strong))
    }

    pub(crate) fn raw_reference(&self, id: u32, offset: u32) -> Option<u32> {
        let value = self.get_field_i32(id, offset) as u32;
        (value != 0).then_some(value)
    }
    #[inline]
    pub(super) fn field_at(&self, id: u32, offset: u32) -> usize {
        self.at(id, OBJECT_HEADER_SIZE as usize + offset as usize)
    }

    pub fn get_field_i8(&self, id: u32, offset: u32) -> i8 {
        self.read(self.field_at(id, offset), 1) as i8
    }
    pub fn put_field_i8(&self, id: u32, offset: u32, value: i8) {
        self.write(self.field_at(id, offset), 1, value as u64);
    }
    pub fn get_field_i16(&self, id: u32, offset: u32) -> i16 {
        self.read(self.field_at(id, offset), 2) as i16
    }
    pub fn put_field_i16(&self, id: u32, offset: u32, value: i16) {
        self.write(self.field_at(id, offset), 2, value as u64);
    }

    // 只有独占完整原子单元的数值字段可放宽顺序，引用仍走独立的 GC 屏障。
    #[inline]
    pub(crate) fn load_field32(&self, id: u32, offset: u32, order: Ordering) -> u32 {
        self.word32(self.field_at(id, offset)).load(order)
    }
    #[inline]
    pub(crate) fn store_field32(&self, id: u32, offset: u32, bits: u32, order: Ordering) {
        self.word32(self.field_at(id, offset)).store(bits, order);
    }
    #[inline]
    pub(crate) fn load_field64(&self, id: u32, offset: u32, order: Ordering) -> u64 {
        self.word64(self.field_at(id, offset)).load(order)
    }
    #[inline]
    pub(crate) fn store_field64(&self, id: u32, offset: u32, bits: u64, order: Ordering) {
        self.word64(self.field_at(id, offset)).store(bits, order);
    }

    #[inline]
    pub fn get_field_i32(&self, id: u32, offset: u32) -> i32 {
        self.read(self.field_at(id, offset), 4) as i32
    }
    #[inline]
    pub fn put_field_i32(&self, id: u32, offset: u32, value: i32) {
        self.write(self.field_at(id, offset), 4, value as u64);
    }
    pub fn get_field_i64(&self, id: u32, offset: u32) -> i64 {
        self.read(self.field_at(id, offset), 8) as i64
    }
    pub fn put_field_i64(&self, id: u32, offset: u32, value: i64) {
        self.write(self.field_at(id, offset), 8, value as u64);
    }
    pub fn get_field_f32(&self, id: u32, offset: u32) -> f32 {
        f32::from_bits(self.read(self.field_at(id, offset), 4) as _)
    }
    pub fn put_field_f32(&self, id: u32, offset: u32, value: f32) {
        self.write(self.field_at(id, offset), 4, value.to_bits() as u64);
    }
    pub fn get_field_f64(&self, id: u32, offset: u32) -> f64 {
        f64::from_bits(self.read(self.field_at(id, offset), 8) as _)
    }
    pub fn put_field_f64(&self, id: u32, offset: u32, value: f64) {
        self.write(self.field_at(id, offset), 8, value.to_bits());
    }
    pub fn put_field_reference(&self, id: u32, offset: u32, value: u32) {
        self.store_reference(self.word32(self.field_at(id, offset)), value);
    }

    pub(crate) fn cas_reference(&self, id: u32, offset: u32, old: u32, new: u32) -> bool {
        self.compare_exchange(
            id,
            OBJECT_HEADER_SIZE as usize + offset as usize,
            4,
            old.into(),
            new.into(),
        )
    }

    pub fn put_field_u32(&self, id: u32, offset: u32, value: u32) {
        self.put_field_reference(id, offset, value);
    }
}
