//! 宽槽和 GC 标记都只用一位。每页 4 KiB，第一次置位时分配。
use std::sync::{
    atomic::{AtomicU64, Ordering::*},
    OnceLock,
};

const PAGE_BITS: usize = 4096 * 8;

#[derive(Debug, Default)]
pub(crate) struct Bitmap {
    words: usize,
    pages: Box<[OnceLock<Box<[AtomicU64]>>]>,
}

impl Bitmap {
    pub fn new(bits: usize) -> Self {
        Self {
            words: bits.div_ceil(64),
            pages: (0..bits.div_ceil(PAGE_BITS))
                .map(|_| OnceLock::new())
                .collect(),
        }
    }

    #[inline]
    pub fn contains(&self, bit: usize) -> bool {
        self.pages[bit / PAGE_BITS]
            .get()
            .is_some_and(|page| page[bit % PAGE_BITS / 64].load(Acquire) & (1 << (bit % 64)) != 0)
    }

    #[inline]
    fn word(&self, bit: usize) -> &AtomicU64 {
        let index = bit / PAGE_BITS;
        let page = self.pages[index].get_or_init(|| {
            let size = (self.words - index * (PAGE_BITS / 64)).min(PAGE_BITS / 64);
            (0..size).map(|_| AtomicU64::new(0)).collect()
        });
        &page[bit % PAGE_BITS / 64]
    }

    // 相邻对象可能由不同线程分配，修改一位时必须保留同一字里的其它标记。
    #[inline]
    pub fn insert(&self, bit: usize) -> bool {
        let mask = 1 << (bit % 64);
        self.word(bit).fetch_or(mask, AcqRel) & mask == 0
    }

    // long[] 和 double[] 的整段数据都属于当前分配，只有首尾可能和别的对象共用标记字。
    pub fn insert_range(&self, mut start: usize, end: usize) {
        while start < end {
            let next = ((start / 64 + 1) * 64).min(end);
            if next - start == 64 {
                self.word(start).store(u64::MAX, Relaxed);
            } else {
                let mask = ((1u64 << (next - start)) - 1) << (start % 64);
                self.word(start).fetch_or(mask, Relaxed);
            }
            start = next;
        }
    }

    #[inline]
    pub fn remove(&self, bit: usize) {
        if let Some(page) = self.pages[bit / PAGE_BITS].get() {
            page[bit % PAGE_BITS / 64].fetch_and(!(1 << (bit % 64)), Relaxed);
        }
    }

    // 仅在新一轮标记开始前清空，跳过从未使用过的页。
    pub fn clear(&self, end: usize) {
        for page in &self.pages[..end.div_ceil(PAGE_BITS)] {
            if let Some(words) = page.get() {
                for word in words {
                    word.store(0, Relaxed);
                }
            }
        }
    }
}

#[test]
fn range_marks_preserve_neighbors_across_pages() {
    let bits = Bitmap::new(PAGE_BITS + 8);
    assert!(bits.pages.iter().all(|p| p.get().is_none()));
    bits.insert(1);
    bits.insert(PAGE_BITS + 7);
    bits.insert_range(5, PAGE_BITS + 3);
    for i in 0..PAGE_BITS + 8 {
        assert_eq!(
            bits.contains(i),
            i == 1 || (5..PAGE_BITS + 3).contains(&i) || i == PAGE_BITS + 7
        );
    }
    assert_eq!(bits.pages[1].get().unwrap().len(), 1);
    bits.clear(PAGE_BITS + 8);
    assert!((0..PAGE_BITS + 8).all(|i| !bits.contains(i)));
}
