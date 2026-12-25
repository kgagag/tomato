//! 验证器和 JIT 共用解码规则。wide 和 iinc 在此规范化。
pub(crate) struct Instruction {
    pub pc: usize,
    pub op: u8,
    pub arg: i32,
    pub dest: Option<usize>,
    pub cases: Vec<(i32, usize)>,
}

fn offset(pc: usize, delta: i32) -> Option<usize> {
    pc.checked_add_signed(delta as isize)
}

pub(crate) fn next(code: &[u8], cursor: &mut usize) -> Option<Instruction> {
    let pos = *cursor;
    let mut pc = pos;
    let mut take = |n| {
        let slice = code.get(pc..pc + n)?;
        pc += n;
        Some(slice)
    };
    let mut op = take(1)?[0];
    let mut dest = None;
    let mut cases = vec![];
    let arg = match op {
        0x10 => take(1)?[0] as i8 as i32,
        0x11 => i16::from_be_bytes(take(2)?.try_into().ok()?) as i32,
        0x12 | 0x15..=0x19 | 0x36..=0x3a | 0xbc => take(1)?[0] as i32,
        0xb9 | 0xba => {
            let index = u16::from_be_bytes(take(2)?.try_into().ok()?);
            let tail = take(2)?;
            if (tail[0] == 0) != (op == 0xba) || tail[1] != 0 {
                return None;
            }
            index as i32
        }
        // 将普通和 wide 的 iinc 都规范成高 16 位槽号、低 16 位有符号增量。
        0x84 => (i32::from(take(1)?[0]) << 16) | i32::from(take(1)?[0] as i8 as u16),
        0xc4 => {
            op = take(1)?[0];
            let index = i32::from(u16::from_be_bytes(take(2)?.try_into().ok()?));
            match op {
                0x15..=0x19 | 0x36..=0x3a => index,
                0x84 => (index << 16) | i32::from(u16::from_be_bytes(take(2)?.try_into().ok()?)),
                _ => return None,
            }
        }
        0x13 | 0x14 | 0xb2..=0xb8 | 0xbb | 0xbd | 0xc0 | 0xc1 => {
            u16::from_be_bytes(take(2)?.try_into().ok()?) as i32
        }
        0xc5 => {
            let index = u16::from_be_bytes(take(2)?.try_into().ok()?);
            take(1)?;
            index as i32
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
            if count < 0 || (op == 0xaa && count == 0) || count as usize > code.len() / 4 {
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
            }
            0
        }
        0x00..=0x0f
        | 0x1a..=0x35
        | 0x3b..=0x83
        | 0x85..=0x98
        | 0xac..=0xb1
        | 0xbe
        | 0xbf
        | 0xc2
        | 0xc3 => 0,
        _ => return None,
    };
    *cursor = pc;
    Some(Instruction {
        pc: pos,
        op,
        arg,
        dest,
        cases,
    })
}
