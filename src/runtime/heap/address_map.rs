// 在虚拟地址空间中连续预留槽位，按需发布，只有实际写入时才触碰数据页。
use std::sync::atomic::{
    AtomicU32, AtomicUsize,
    Ordering::{Acquire, Release},
};
pub(crate) const PAGE_SIZE: usize = 4096;
pub(crate) const PRESENT: u32 = 2;

#[derive(Default)]
pub(crate) struct AddressMap {
    slots: Box<[AtomicU32]>,
    published: AtomicUsize,
}

impl AddressMap {
    pub(super) fn new(len: usize) -> Self {
        Self {
            // SAFETY: 0 是 AtomicU32 的有效初始值，同时表示未分配的编号。
            slots: unsafe { Box::new_zeroed_slice(len).assume_init() },
            published: AtomicUsize::new(0),
        }
    }

    pub(super) fn reserve(&self, id: usize) {
        if id >= self.published.load(std::sync::atomic::Ordering::Relaxed) {
            self.published
                .store((id + PAGE_SIZE) & !(PAGE_SIZE - 1), Release);
        }
    }
    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }
    pub(crate) fn jit_slots(&self) -> *const AtomicU32 {
        self.slots.as_ptr()
    }
    pub(crate) fn get(&self, id: usize) -> Option<&AtomicU32> {
        if id >= self.published.load(Acquire) {
            return None;
        }
        self.slots.get(id)
    }
}
impl std::ops::Index<usize> for AddressMap {
    type Output = AtomicU32;
    fn index(&self, id: usize) -> &AtomicU32 {
        &self.slots[id]
    }
}
