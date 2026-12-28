//! 按大小找到最小的可用块，按地址合并相邻空闲块。调用方持有分配池锁。
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct FreeList {
    addresses: BTreeMap<usize, usize>,
    sizes: BTreeSet<(usize, usize)>,
}

impl FreeList {
    pub fn ranges(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        self.addresses.iter().map(|(&pos, &len)| pos..pos + len)
    }

    pub fn largest(&self) -> usize {
        self.sizes.last().map_or(0, |p| p.0)
    }

    fn remove(&mut self, start: usize, size: usize) {
        self.addresses.remove(&start);
        self.sizes.remove(&(size, start));
    }

    pub fn release(&mut self, mut start: usize, mut size: usize) {
        if size == 0 {
            return;
        }
        if let Some((&prev, &len)) = self.addresses.range(..start).next_back() {
            debug_assert!(prev + len <= start);
            if prev + len == start {
                self.remove(prev, len);
                start = prev;
                size += len;
            }
        }
        let end = start + size;
        if let Some(&len) = self.addresses.get(&end) {
            self.remove(end, len);
            size += len;
        }
        self.addresses.insert(start, size);
        self.sizes.insert((size, start));
    }

    pub fn take(&mut self, min: usize, preferred: usize) -> Option<(usize, usize)> {
        let &(size, start) = self.sizes.range((min, 0)..).next()?;
        let taken = preferred.min(size);
        self.remove(start, size);
        self.release(start + taken, size - taken);
        Some((start, taken))
    }
}

#[test]
fn split_and_join_both_neighbors() {
    let mut list = FreeList::default();
    list.release(8, 16);
    list.release(32, 32);
    assert_eq!(list.take(40, 40), None);
    assert_eq!(list.take(8, 8), Some((8, 8)));
    list.release(24, 8);
    assert_eq!(list.take(48, 64), Some((16, 48)));
    assert_eq!(list.take(8, 8), None);
}

// 堆地址按 8 字节对齐。最低位为 1 表示该对象的后续数据可能在别的块。
pub(crate) const SPLIT: usize = 1;

// 每段只记录逻辑结束位置和物理结束位置。段边界对齐到 8 字节，
// 任何一次原子字段读写都只涉及一段。发布之后直到对象死亡，映射不变。
#[derive(Default)]
pub(crate) struct Segments {
    ends: Vec<(usize, usize)>,
}

impl Segments {
    pub fn push(&mut self, start: usize, len: usize) {
        let offset = self.ends.last().map_or(0, |p| p.0);
        self.ends.push((offset + len, start + len));
    }

    pub fn position(&self, offset: usize) -> usize {
        self.span(offset, false).0
    }

    // 返回起始物理地址以及沿复制方向可连续访问的字节数（含当前字节）。
    pub fn span(&self, offset: usize, reverse: bool) -> (usize, usize) {
        let index = self.ends.partition_point(|&(end, _)| end <= offset);
        let (end, physical_end) = self.ends[index];
        let remaining = end - offset;
        let length = if reverse {
            let begin = if index == 0 {
                0
            } else {
                self.ends[index - 1].0
            };
            offset + 1 - begin
        } else {
            remaining
        };
        (physical_end - remaining, length)
    }

    pub fn blocks(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let mut previous = 0;
        self.ends.iter().map(move |&(end, physical_end)| {
            let len = end - previous;
            previous = end;
            (physical_end - len, len)
        })
    }
}

impl FreeList {
    // 剩余部分能整块取出时优先最佳匹配，否则优先吃掉最大的空闲块，减少段数。
    pub fn take_part(&mut self, remaining: usize) -> (usize, usize) {
        if let Some(block) = self.take(remaining, remaining) {
            return block;
        }
        let &(size, start) = self.sizes.last().expect("reserved heap space");
        self.remove(start, size);
        (start, size)
    }
}
