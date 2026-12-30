//! 从后往前看，哪些局部变量在下一次赋值前还会被读取。
//! 跳转目标只需要接收这些值，分支内的临时变量可以使用不同的类型。
use super::{decode, local_slot, Body, ExceptionTable, Instruction, SLOTS};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Live([u64; SLOTS / 64]);

impl Live {
    pub const ALL: Self = Self([u64::MAX; SLOTS / 64]);

    pub fn contains(self, i: usize) -> bool {
        self.0[i / 64] & (1 << (i % 64)) != 0
    }

    fn union(&mut self, other: Self) {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            *a |= b;
        }
    }
}

// OSR 需要同时看循环后的代码和异常处理器。只保留下一次赋值前会读取的槽。
pub(super) fn whole_method(
    code: &[u8],
    start: usize,
    end: usize,
    handlers: &[ExceptionTable],
) -> Option<Vec<Live>> {
    if code.len() > super::NORMAL_BYTES {
        return None;
    }
    let (all, _) = decode(code, 0, code.len())?;
    if !all.iter().any(|i| i.pc == start) || (end != code.len() && !all.iter().any(|i| i.pc == end))
    {
        return None;
    }
    let mut live = compute(&all, 0, code.len(), Live::default(), handlers)?;
    Some(live.split_off(start))
}

pub(super) fn analyze(body: &Body, code: &[Instruction]) -> Option<Vec<Live>> {
    if body.osr && !body.handlers.is_empty() {
        // 看不到整个方法时，循环外的异常处理器仍可能读取任意局部变量。
        return Some(vec![Live::ALL; body.end - body.start + 1]);
    }
    let exit = if body.osr { Live::ALL } else { Live::default() };
    compute(code, body.start, body.end, exit, body.handlers)
}

fn compute(
    code: &[Instruction],
    start: usize,
    end: usize,
    exit: Live,
    handlers: &[ExceptionTable],
) -> Option<Vec<Live>> {
    let mut entry = vec![Live::default(); end - start + 1];
    entry[end - start] = exit;
    // 回跳可能把下一轮需要的变量带回本轮，直到所有入口都不再变化。
    loop {
        let mut changed = false;
        let mut live = entry[end - start];
        for ins in code.iter().rev() {
            if matches!(ins.op, 0xa7 | 0xaa..=0xb1 | 0xbf | 0xc8) {
                live = Live::default();
            }
            for target in ins.dest.into_iter().chain(ins.cases.iter().map(|c| c.1)) {
                live.union(entry[target - start]);
            }
            if ins.op == 0x84 {
                // iinc 先读后写。
                let i = (ins.arg as u32 >> 16) as usize;
                *live.0.get_mut(i / 64)? |= 1 << (i % 64);
            } else if matches!(ins.op, 0x15..=0x2d | 0x36..=0x4e) {
                let (kind, i) = local_slot(ins);
                for slot in i..=i + usize::from(kind.wide()) {
                    let word = live.0.get_mut(slot / 64)?;
                    let bit = 1 << (slot % 64);
                    if ins.op < 0x36 {
                        *word |= bit;
                    } else {
                        *word &= !bit;
                    }
                }
            }
            // 正常路径上已经不用的局部变量，catch 或 finally 可能还要读。
            // 在发生异常的指令之前恢复栈帧，处理器从解释器重新进入。
            for h in handlers {
                if (h.start_pc as usize..h.end_pc as usize).contains(&ins.pc) {
                    live.union(*entry.get((h.handler_pc as usize).checked_sub(start)?)?);
                }
            }
            let old = &mut entry[ins.pc - start];
            changed |= *old != live;
            *old = live;
        }
        if !changed {
            return Some(entry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze_bytes(code: &[u8]) -> Vec<Live> {
        let (ops, _) = decode(code, 0, code.len()).unwrap();
        compute(&ops, 0, code.len(), Live::default(), &[]).unwrap()
    }

    #[test]
    fn backedge_keeps_next_iterations_inputs_and_iinc_reads() {
        // iload_0; pop; iinc 1,1; goto 0
        let live = analyze_bytes(&[0x1a, 0x57, 0x84, 1, 1, 0xa7, 0xff, 0xfb]);
        assert!(live[5].contains(0));
        assert!(live[5].contains(1));
        assert!(!live[5].contains(2));
    }

    #[test]
    fn wide_load_crosses_bitmap_words_and_store_kills_both_slots() {
        // lconst_0; lstore 63; lload 63; lreturn
        let live = analyze_bytes(&[0x09, 0x37, 63, 0x16, 63, 0xad]);
        for i in [63, 64] {
            assert!(!live[1].contains(i));
            assert!(live[3].contains(i));
        }
        let (ops, _) = decode(&[0xc4, 0x16, 1, 255, 0xad], 0, 5).unwrap();
        assert!(compute(&ops, 0, 5, Live::default(), &[]).is_none());
    }

    #[test]
    fn branch_includes_values_read_only_on_the_taken_path() {
        // iload_0; ifeq 6; iconst_0; ireturn; iload_1; ireturn
        let live = analyze_bytes(&[0x1a, 0x99, 0, 5, 0x03, 0xac, 0x1b, 0xac]);
        assert!(live[1].contains(1));
        assert!(!live[4].contains(1));
    }
}
