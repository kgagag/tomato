use super::*;
pub(super) const TYPES: [Kind; 5] = [Int, Long, Float, Double, Ref];

pub(super) fn local_slot(ins: &Instruction) -> (Kind, usize) {
    let op = ins.op;
    let store = op >= 0x36;
    let n = (op - if store { 0x36 } else { 0x15 }) as usize;
    if n < 5 {
        (TYPES[n], ins.arg as usize)
    } else {
        (TYPES[(n - 5) / 4], (n - 5) % 4)
    }
}

// javac 常在循环前把迭代器存进局部变量。区分“从未写过”和“进入循环后没再写过”。
pub(super) fn last_writes(code: &[Instruction], slots: usize) -> Option<Vec<Option<usize>>> {
    let mut last = vec![None; slots];
    for ins in code {
        if matches!(ins.op, 0x36..=0x4e) {
            let (kind, i) = local_slot(ins);
            for slot in i..=i + usize::from(kind.wide()) {
                *last.get_mut(slot)? = Some(ins.pc);
            }
        } else if ins.op == 0x84 {
            *last.get_mut((ins.arg as u32 >> 16) as usize)? = Some(ins.pc);
        }
    }
    Some(last)
}

pub(super) fn local(r: &mut Registers, ins: &Instruction) -> Option<()> {
    let (k, i) = local_slot(ins);
    if ins.op >= 0x36 {
        let v = r.pop(k)?;
        r.set(i, Reg(k, v))?;
    } else {
        r.stack.push(Reg(k, r.get(i, k)?));
    }

    Some(())
}
