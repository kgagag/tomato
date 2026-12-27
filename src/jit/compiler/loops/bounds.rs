//! 首轮已经通过检查。后续轮次只保留依赖变化值的计算，同一下标只比较一次上界。
use super::{mapped, Step, Values};
use cranelift_codegen::{
    cursor::{Cursor, FuncCursor},
    ir::{
        condcodes::{CondCode, IntCC},
        types::I32,
        Block, Function, InstBuilder, InstructionData, Opcode, Value,
    },
};
use std::collections::{HashMap, HashSet};

pub(super) fn simplify(
    f: &mut Function,
    at: Block,
    steps: Vec<Step>,
    values: &Values,
    changing: &HashSet<Value>,
) -> Vec<Step> {
    let mut tests = HashMap::new();
    let mut both = HashMap::new();
    let mut ranges: HashMap<Value, Vec<(usize, Value, IntCC)>> = HashMap::new();
    let mut body = Vec::new();
    for step in steps {
        match step {
            Step::Compute(i, ref args) => {
                let v = f.dfg.first_result(i);
                if !changing.contains(&v) {
                    continue;
                }
                if let InstructionData::IntCompare { cond, .. } = f.dfg.insts[i] {
                    tests.insert(v, (args[0], args[1], cond));
                } else if f.dfg.insts[i].opcode() == Opcode::Band {
                    // 例如 类型正确 && 下标合法。首轮成功后只需验证仍会变化的布尔比较。
                    for (a, b) in [(args[0], args[1]), (args[1], args[0])] {
                        if !changing.contains(&a) && tests.contains_key(&b) {
                            both.insert(v, b);
                        }
                    }
                }
                body.push(Some(step));
            }
            Step::Guard(mut v, yes) if changing.contains(&v) => {
                if yes {
                    v = both.get(&v).copied().unwrap_or(v);
                }
                if let Some(&(index, limit, cond)) = tests.get(&v) {
                    let cc = if yes { cond } else { cond.complement() };
                    if matches!(
                        cc,
                        IntCC::UnsignedLessThan | IntCC::SignedLessThan | IntCC::NotEqual
                    ) && f.dfg.value_type(index) == I32
                        && !changing.contains(&limit)
                    {
                        ranges
                            .entry(index)
                            .or_default()
                            .push((body.len(), limit, cc));
                    }
                }
                body.push(Some(Step::Guard(v, yes)));
            }
            Step::Write(..) => body.push(Some(step)),
            _ => (),
        }
    }
    for (index, group) in ranges {
        if group.len() < 2 || !group.iter().any(|g| g.2 == IntCC::UnsignedLessThan) {
            continue;
        }
        // i < min(size, length) 同时保证 i != size。更严格的条件不成立时回原路径判断。
        // 有符号的负上界必须让快速路径失败，不能当成很大的无符号长度。
        let mut cur = FuncCursor::new(f).at_bottom(at);
        let zero = cur.ins().iconst(I32, 0);
        let mut end = None;
        for &(pos, bound, cc) in &group {
            let mut limit = mapped(values, bound);
            if cc == IntCC::SignedLessThan {
                limit = cur.ins().smax(limit, zero);
            }
            end = Some(end.map_or(limit, |old| cur.ins().umin(old, limit)));
            body[pos] = None;
        }
        body[group[0].0] = Some(Step::Range(index, end.unwrap()));
    }
    body.into_iter().flatten().collect()
}
