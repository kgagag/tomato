//! 保持调用点的栈 16 字节对齐。大栈帧逐页触碰，避免跨过保护页。
use super::*;
#[derive(Default)]
pub(super) struct Frames {
    pub ranges: Vec<[u32; 3]>,
    unwind: Vec<Vec<u8>>,
}
impl Frames {
    pub fn enter(&mut self, a: &mut Asm, alloc: &Allocation, windows: bool) -> usize {
        let start = a.pos();
        let size = alloc.frame + 8;
        let mut codes = Vec::new();
        let mut remain = size;
        while remain != 0 {
            let n = remain.min(4096);
            a.put(&[0x48, 0x81, 0xec]);
            a.put(&(n as u32).to_le_bytes());
            // UWOP_ALLOC_LARGE，第二个槽是以 8 字节为单位的大小。
            codes.push([(a.pos() - start) as u8, 1, (n / 8) as u8, (n / 2048) as u8]);
            if n >= 4096 {
                a.put(&[0x85, 0x04, 0x24])
            }
            remain -= n;
        }
        for (i, &reg) in alloc.saved.iter().enumerate() {
            let off = size / 8 - i - 1;
            a.store(I64, reg, SP, (off * 8) as i32);
            codes.push([
                (a.pos() - start) as u8,
                (reg as u8) << 4 | 4,
                off as u8,
                (off >> 8) as u8,
            ]);
        }
        if windows {
            let mut info = vec![1, (a.pos() - start) as u8, (codes.len() * 2) as u8, 0];
            for c in codes.iter().rev() {
                info.extend(c)
            }
            self.unwind.push(info);
            self.ranges.push([start as u32, 0, 0]);
        }
        size
    }
    pub fn leave(a: &mut Asm, alloc: &Allocation) {
        let size = alloc.frame + 8;
        for (i, &reg) in alloc.saved.iter().enumerate().rev() {
            a.load(I64, reg, SP, (size - 8 * (i + 1)) as i32)
        }
        a.put(&[0x48, 0x81, 0xc4]);
        a.put(&(size as u32).to_le_bytes());
        a.put(&[0xc3]);
    }
    pub fn finish(&mut self, a: &mut Asm) {
        if let Some(last) = self.ranges.last_mut() {
            last[1] = a.pos() as u32
        }
    }
    pub fn append_info(&mut self, a: &mut Asm) {
        if self.ranges.is_empty() {
            return;
        }
        while !a.pos().is_multiple_of(4) {
            a.put(&[0])
        }
        for (range, info) in self.ranges.iter_mut().zip(&self.unwind) {
            range[2] = a.pos() as u32;
            a.put(info);
        }
    }
}
