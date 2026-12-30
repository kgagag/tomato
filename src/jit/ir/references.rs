//! 引用范围和对象起始位检查。只有所有来路都已检查且期间无调用，才复用。
//! 记录的是引用有效性，不是对象内容。类号、数组边界和可变字段仍按原顺序访问。
use super::*;

pub(super) struct Check {
    id: Value,
    start: Inst,
    pass: Block,
}

impl Function {
    pub fn record_reference_check(&mut self, id: Value, max_id: Value) {
        self.references.push(Check {
            id,
            start: self.value_def(max_id).inst().unwrap(),
            pass: self.current_block().unwrap(),
        });
    }

    pub fn reuse_reference_checks(&mut self) -> usize {
        let checks = std::mem::take(&mut self.references);
        if checks.len() < 2 {
            return 0;
        }
        let dom = DominatorTree::new(self);
        let mut proven = vec![None; self.blocks.len()];
        for check in &checks {
            proven[check.pass] = Some(check.id);
        }
        // 先查原控制流，再改跳转，避免分析过程中改变前驱关系。
        let mut pending = Vec::new();
        let redundant: Vec<_> = checks
            .into_iter()
            .filter(|c| self.already_checked(c, &dom, &proven, &mut pending))
            .collect();
        let mut removed = 0;
        for c in redundant {
            let b = self.insts[c.start].owner;
            let code = &mut self.blocks[b].code;
            let start = code.iter().position(|&i| i == c.start).unwrap();
            // 只删除原样的范围检查，防止其它优化在分支前插入的操作被一起删除。
            let [load, compare, branch] = code[start..] else {
                continue;
            };
            if !matches!(self.insts[load].op, Op::Load(_, Memory::ReadOnly))
                || self.insts[compare].op != Op::Icmp(IntCC::UnsignedLessThanOrEqual)
                || self.insts[branch].op != Op::Brif
            {
                continue;
            }
            for i in code.drain(start..) {
                self.insts[i].owner = usize::MAX;
            }
            self.at_bottom(b).jump(c.pass, &[]);
            removed += 1;
        }
        removed
    }

    fn already_checked(
        &self,
        check: &Check,
        dom: &DominatorTree,
        proven: &[Option<Value>],
        pending: &mut Vec<(Block, Value)>,
    ) -> bool {
        // 汇合点按每条边的实际参数分别追溯。只要一条路径没有证明，就保留检查。
        // 限制遍历总量，遇到环或过多分支时保守退出。
        pending.clear();
        pending.push((self.insts[check.start].owner, check.id));
        for _ in 0..64 {
            let Some((b, id)) = pending.pop() else {
                return true;
            };
            if Some(b) == self.entry_block()
                || self
                    .block_insts(b)
                    .any(|i| matches!(self.insts[i].op, Op::Call(_) | Op::Indirect | Op::JavaCall))
            {
                return false;
            }
            if b != check.pass && proven[b] == Some(id) {
                continue;
            }
            let param = match self.value_def(id) {
                ValueDef::Result(i) if self.inst_block(i) == Some(b) => return false,
                ValueDef::Param(p) if p == b => self.block_params(b).iter().position(|&v| v == id),
                _ => None,
            };
            let preds = &dom.predecessors[b];
            if preds.is_empty() || preds.len() > 64 {
                return false;
            }
            // 同一个条件跳转的两条边可能传入不同的值。
            let mut previous = None;
            for &pred in preds {
                if previous == Some(pred) {
                    continue;
                }
                previous = Some(pred);
                let branch = &self.insts[self.last_inst(pred).unwrap()];
                for edge in branch.edges.iter().filter(|e| e.block == b) {
                    let arg = param.map_or(id, |pos| edge.args[pos]);
                    pending.push((pred, arg));
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 模拟范围和起始位两段检查，返回第一条检查指令供断言使用。
    fn guard(f: &mut Function, table: Value, id: Value, fail: Block) -> Inst {
        let bitmap = f.create_block();
        let pass = f.create_block();
        let max_id = f.load(I32, Memory::ReadOnly, table, 16);
        let valid = f.icmp(IntCC::UnsignedLessThanOrEqual, id, max_id);
        f.brif(valid, bitmap, &[], fail, &[]);
        let bits = f.at_bottom(bitmap).atomic_load(I64, table);
        f.brif(bits, pass, &[], fail, &[]);
        f.switch_to_block(pass);
        f.record_reference_check(id, max_id);
        f.value_def(max_id).inst().unwrap()
    }

    #[test]
    fn preserve_checks_after_calls_and_unproven_paths() {
        let mut f = Function::new();
        let [entry, fail, next, join] = std::array::from_fn(|_| f.create_block());
        let table = f.append_block_param(entry, I64);
        let a = f.append_block_param(entry, I32);
        let b = f.append_block_param(entry, I32);
        let alias = f.append_block_param(next, I32);
        f.switch_to_block(entry);
        let first = guard(&mut f, table, a, fail);
        f.brif(a, next, &[a], join, &[]);
        f.switch_to_block(next);
        let same = guard(&mut f, table, alias, fail);
        let other = guard(&mut f, table, b, fail);
        f.indirect(table, &[], &[]);
        let after_call = guard(&mut f, table, b, fail);
        f.jump(join, &[]);
        f.switch_to_block(join);
        let merged = guard(&mut f, table, b, fail);
        f.return_(&[]);
        f.at_bottom(fail).return_(&[]);

        f.reuse_reference_checks();
        assert_eq!(f.inst_block(same), None);
        for i in [first, other, after_call, merged] {
            assert!(f.inst_block(i).is_some());
        }
    }

    #[test]
    fn a_join_requires_proof_for_each_argument() {
        for (right_checked, call, reuse) in [
            (true, false, true),
            (false, false, false),
            (true, true, false),
        ] {
            let mut f = Function::new();
            let [entry, left, right, join, fail] = std::array::from_fn(|_| f.create_block());
            let table = f.append_block_param(entry, I64);
            let a = f.append_block_param(entry, I32);
            let b = f.append_block_param(entry, I32);
            let id = f.append_block_param(join, I32);
            f.switch_to_block(entry);
            f.brif(a, left, &[], right, &[]);
            f.switch_to_block(left);
            guard(&mut f, table, a, fail);
            f.jump(join, &[a]);
            f.switch_to_block(right);
            if right_checked {
                guard(&mut f, table, b, fail);
            }
            if call {
                f.indirect(table, &[], &[]);
            }
            f.jump(join, &[b]);
            f.switch_to_block(join);
            let check = guard(&mut f, table, id, fail);
            f.return_(&[]);
            f.at_bottom(fail).return_(&[]);
            assert_eq!(f.reuse_reference_checks(), usize::from(reuse));
            assert_eq!(f.inst_block(check).is_none(), reuse);
        }
    }
}
