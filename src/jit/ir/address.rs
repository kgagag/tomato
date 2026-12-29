use super::*;

impl Function {
    // 把 base + (index << n) 合成一条 ARM64 add。多个使用者共享的中间结果仍单独计算。
    pub fn fold_addresses(&mut self) {
        let mut uses = vec![0usize; self.num_values()];
        for &b in &self.order {
            for i in self.block_insts(b) {
                for v in self.insts[i].inputs() {
                    uses[v] += 1;
                }
            }
        }
        for i in 0..self.insts.len() {
            let node = &self.insts[i];
            if node.owner == usize::MAX
                || node.op != Op::Iadd
                || self.value_type(node.args[0]) != I64
            {
                continue;
            }
            let mut index = node.args[1];
            let mut shift = None;
            if let Some(def) = self.value_def(index).inst().filter(|_| uses[index] == 1) {
                let scale = &self.insts[def];
                let power = match scale.op {
                    Op::Ishl => self.constant(scale.args[1]),
                    Op::Imul => self
                        .constant(scale.args[1])
                        .filter(|&n| n > 0 && (n as u64).is_power_of_two())
                        .map(|n| i64::from(n.trailing_zeros())),
                    _ => None,
                };
                if let Some(n) = power.filter(|n| (0..=4).contains(n)) {
                    shift = Some(n as u8);
                    index = scale.args[0];
                    self.insts[def].owner = usize::MAX;
                }
            }
            if let Some(def) = self.value_def(index).inst().filter(|_| uses[index] == 1) {
                let cast = &self.insts[def];
                if cast.op == Op::Uextend && self.value_type(cast.args[0]) == I32 {
                    shift.get_or_insert(0);
                    index = cast.args[0];
                    self.insts[def].owner = usize::MAX;
                }
            }
            if let Some(n) = shift {
                self.insts[i].op = Op::IaddScaled(n);
                self.insts[i].args[1] = index;
            }
        }
        for b in &mut self.blocks {
            b.code.retain(|&i| self.insts[i].owner != usize::MAX);
        }
    }
}
