//! 跳转必须落在指令边界。只有已校验整个方法的 OSR 才允许跳出编译区域。
use std::collections::BTreeSet;

pub(super) use crate::classfile::bytecode::Instruction;
pub(super) fn decode(
    code: &[u8],
    start: usize,
    end: usize,
) -> Option<(Vec<Instruction>, BTreeSet<usize>)> {
    region(code, start, end, false)
}

pub(super) fn region(
    code: &[u8],
    start: usize,
    end: usize,
    verified_method: bool,
) -> Option<(Vec<Instruction>, BTreeSet<usize>)> {
    let mut pc = start;
    let mut ops = Vec::new();
    // 只有真正的跳转目标才需要块参数，内联入口可以沿用调用方的寄存器。
    let mut labels = BTreeSet::new();
    let code = code.get(..end)?;
    while pc < end {
        let ins = crate::classfile::bytecode::next(code, &mut pc)?;
        if ins.op == 0xc5 || ins.cases.len() > 128 {
            return None;
        }
        labels.extend(ins.dest);
        labels.extend(ins.cases.iter().map(|&(_, target)| target));
        ops.push(ins);
    }
    if verified_method {
        // whole_method 已经核对过外部目标。这里只构造区间内部的基本块。
        labels.retain(|pc| (start..=end).contains(pc));
    }
    for &label in &labels {
        if label != end && ops.binary_search_by_key(&label, |i| i.pc).is_err() {
            return None;
        }
    }
    Some((ops, labels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_preserves_index_and_signed_increment() {
        let code = [0xc4, 0x15, 1, 4, 0xc4, 0x84, 1, 4, 0xfc, 0x18, 0xac];
        let (ops, _) = decode(&code, 0, code.len()).unwrap();
        assert_eq!((ops[0].op, ops[0].arg), (0x15, 260));
        assert_eq!(
            (ops[1].op, ops[1].arg >> 16, ops[1].arg as i16),
            (0x84, 260, -1000)
        );
        assert_eq!(ops[2].pc, 10);
        let bad = [0xa7, 0, 4, 0xc4, 0x15, 1, 4];
        assert!(decode(&bad, 0, bad.len()).is_none());
        assert!(decode(&[0xba, 0, 1, 1, 0], 0, 5).is_none());
        assert!(decode(&[0xb9, 0, 1, 0, 0], 0, 5).is_none());
    }
}
