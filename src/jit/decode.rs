//! 先找到每条指令的边界，禁止跳进操作数或跳出编译区域。
use std::collections::BTreeSet;

pub(super) struct Instruction {
    pub pc: usize,
    pub op: u8,
    pub arg: i32,
    pub dest: Option<usize>,
    pub cases: Vec<(i32, usize)>,
}

fn offset(pc: usize, delta: i32) -> Option<usize> {
    pc.checked_add_signed(delta as isize)
}

pub(super) fn decode(
    code: &[u8],
    start: usize,
    end: usize,
) -> Option<(Vec<Instruction>, BTreeSet<usize>)> {
    let mut pc = start;
    let mut ops = Vec::new();
    // 只有真正的跳转目标才需要块参数，内联入口可以沿用调用方的寄存器。
    let mut labels = BTreeSet::new();
    let code = code.get(..end)?;
    while pc < end {
        let pos = pc;
        let mut take = |n| {
            let slice = code.get(pc..pc + n)?;
            pc += n;
            Some(slice)
        };
        let op = take(1)?[0];
        let mut dest = None;
        let mut cases = vec![];
        let arg = match op {
            0x10 => take(1)?[0] as i8 as i32,
            0x11 => i16::from_be_bytes(take(2)?.try_into().ok()?) as i32,
            0x12 | 0x15..=0x19 | 0x36..=0x3a | 0xbc => take(1)?[0] as i32,
            0xb9 => {
                let index = u16::from_be_bytes(take(2)?.try_into().ok()?);
                let tail = take(2)?;
                if tail[0] == 0 || tail[1] != 0 {
                    return None;
                }
                index as i32
            }
            0x13 | 0x14 | 0x84 | 0xb2..=0xb8 | 0xbb | 0xbd | 0xc0 | 0xc1 => {
                u16::from_be_bytes(take(2)?.try_into().ok()?) as i32
            }
            0x99..=0xa7 | 0xc6..=0xc8 => {
                let delta = if op == 0xc8 {
                    i32::from_be_bytes(take(4)?.try_into().ok()?)
                } else {
                    i16::from_be_bytes(take(2)?.try_into().ok()?) as i32
                };
                dest = Some(offset(pos, delta)?);
                0
            }
            0xaa | 0xab => {
                take(3 - pos % 4)?;
                let mut word = || Some(i32::from_be_bytes(take(4)?.try_into().ok()?));
                dest = Some(offset(pos, word()?)?);
                let (low, count) = if op == 0xaa {
                    let low = word()?;
                    (low, word()?.checked_sub(low)?.checked_add(1)?)
                } else {
                    (0, word()?)
                };
                if !(0..=128).contains(&count) || (op == 0xaa && count == 0) {
                    return None;
                }
                for i in 0..count {
                    let key = if op == 0xaa {
                        low.checked_add(i)?
                    } else {
                        word()?
                    };
                    if cases.last().is_some_and(|&(prev, _)| key <= prev) {
                        return None;
                    }
                    let target = offset(pos, word()?)?;
                    cases.push((key, target));
                    labels.insert(target);
                }
                0
            }
            0x00..=0x0f | 0x1a..=0x35 | 0x3b..=0x83 | 0x85..=0x98 | 0xac..=0xb1 | 0xbe | 0xbf => 0,
            _ => return None,
        };
        labels.extend(dest);
        ops.push(Instruction {
            pc: pos,
            op,
            arg,
            dest,
            cases,
        });
    }
    for &label in &labels {
        if label != end && ops.binary_search_by_key(&label, |i| i.pc).is_err() {
            return None;
        }
    }
    Some((ops, labels))
}
