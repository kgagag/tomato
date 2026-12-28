//! 引用 n 对应第 n-1 个 8 字节单元。0 留给 null，不在堆里占用一个单元。
//! 每个区域只需一个起始位图，按物理顺序扫描，不需要为每个对象分配编号。
use super::*;
use std::sync::atomic::AtomicBool;

pub(super) const REGION: usize = 1024 * 1024;
pub const MAX_HEAP: usize = 32 << 30;
const SLOTS: usize = REGION / 8;
const WORDS: usize = SLOTS / 64;

#[inline]
pub(super) fn encode(start: usize) -> u32 {
    debug_assert!(start.is_multiple_of(8) && start / 8 < u32::MAX as usize);
    (start / 8 + 1) as u32
}

#[inline]
pub(super) fn decode(id: u32) -> usize {
    (id as usize - 1) * 8
}

#[derive(Default)]
pub(super) struct Starts {
    pub words: Box<[AtomicU64]>,
    // 只访问可能有对象头的区域。巨型数组中间的数据页不需要扫描。
    active: Box<[AtomicBool]>,
}

impl Starts {
    pub fn new(size: usize) -> Self {
        Self {
            words: words((size / 8 + 1).div_ceil(64)),
            active: (0..=size / REGION)
                .map(|_| AtomicBool::new(false))
                .collect(),
        }
    }

    // 在发出 TLAB 时登记整个可分配范围。大对象只登记起点。
    pub fn reserve(&self, start: usize, last: usize) {
        let first = encode(start) as usize / SLOTS;
        let end = encode(last) as usize / SLOTS;
        for flag in &self.active[first..=end] {
            flag.store(true, Release);
        }
    }

    // Full GC 结束后失效的 TLAB 不再占用扫描范围。
    pub fn trim(&self, end: usize) {
        for flag in &self.active[end.div_ceil(SLOTS)..] {
            flag.store(false, Relaxed);
        }
    }

    #[inline]
    pub fn publish(&self, id: u32) {
        self.words[id as usize / 64].fetch_or(1 << (id % 64), Release);
    }

    pub fn remove(&self, id: u32) {
        self.words[id as usize / 64].fetch_and(!(1 << (id % 64)), Release);
    }

    pub fn contains(&self, id: u32) -> bool {
        self.words
            .get(id as usize / 64)
            .is_some_and(|word| word.load(Acquire) & (1 << (id % 64)) != 0)
    }

    fn active_words(&self, end: usize) -> impl Iterator<Item = (usize, &AtomicU64)> {
        self.words[..end.div_ceil(64)]
            .chunks(WORDS)
            .enumerate()
            .filter(|(region, _)| self.active[*region].load(Acquire))
            .flat_map(|(region, words)| {
                words
                    .iter()
                    .enumerate()
                    .map(move |(i, word)| (region * WORDS + i, word))
            })
    }

    // 只有 Full GC 停下所有线程后才可批量撤销已死亡对象的起始位。
    pub fn retain(&self, end: usize, marked: &Bitmap) {
        for (i, word) in self.active_words(end) {
            let old = word.load(Relaxed);
            let live = old & marked.mask(i);
            if old != live {
                word.store(live, Relaxed);
            }
        }
    }

    pub fn iter(&self, end: usize) -> impl Iterator<Item = u32> + '_ {
        self.active_words(end).flat_map(move |(i, word)| {
            let mut bits = word.load(Acquire);
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let id = i * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                (id < end).then_some(id as u32)
            })
        })
    }
}
