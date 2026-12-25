//! 对象编号连续增长。只为发过编号的页分配存储，页发布后直到堆销毁都不移动。
use std::sync::{
    atomic::{AtomicPtr, AtomicU32, Ordering::Release},
    OnceLock,
};

pub(crate) const PAGE_SHIFT: u32 = 12;
pub(crate) const PAGE_SIZE: usize = 1 << PAGE_SHIFT;
// 对象按 8 字节对齐。最低位留给 SPLIT，第二位区分地址 0 和已回收的表项。
pub(crate) const PRESENT: u32 = 2;

#[derive(Default)]
pub(crate) struct AddressMap {
    len: usize,
    pages: Box<[OnceLock<Box<[AtomicU32]>>]>,
    // 机器码不依赖 Rust 的 OnceLock 内存布局。
    jit_pages: Box<[AtomicPtr<AtomicU32>]>,
}

impl AddressMap {
    pub(super) fn new(len: usize) -> Self {
        let count = len.div_ceil(PAGE_SIZE);
        Self {
            len,
            pages: (0..count).map(|_| OnceLock::new()).collect(),
            jit_pages: (0..count).map(|_| AtomicPtr::default()).collect(),
        }
    }

    // 在分配池锁内按编号顺序调用。第 0 号永远保留给 null。
    pub(super) fn reserve(&self, id: usize) {
        if id == 1 || id.is_multiple_of(PAGE_SIZE) {
            let page = id / PAGE_SIZE;
            let size = PAGE_SIZE.min(self.len - page * PAGE_SIZE);
            let slots =
                self.pages[page].get_or_init(|| (0..size).map(|_| AtomicU32::new(0)).collect());
            self.jit_pages[page].store(slots.as_ptr().cast_mut(), Release);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn jit_pages(&self) -> *const AtomicPtr<AtomicU32> {
        self.jit_pages.as_ptr()
    }

    #[inline]
    pub(crate) fn get(&self, id: usize) -> Option<&AtomicU32> {
        self.pages.get(id / PAGE_SIZE)?.get()?.get(id % PAGE_SIZE)
    }
}

impl std::ops::Index<usize> for AddressMap {
    type Output = AtomicU32;

    #[inline]
    fn index(&self, id: usize) -> &AtomicU32 {
        self.get(id).expect("unallocated object ID")
    }
}
