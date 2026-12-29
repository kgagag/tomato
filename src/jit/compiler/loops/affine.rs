//! 对没有副作用的整数循环，把多次 x = a*x + b 合成一次。
//! 在回跳处加速，首轮、尾部、预算耗尽和解释器恢复都走原路径。
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Linear {
    input: Option<Value>,
    mul: i64,
    add: i64,
}

impl Linear {
    fn var(v: Value) -> Self {
        Self {
            input: Some(v),
            mul: 1,
            add: 0,
        }
    }

    fn constant(n: i64) -> Self {
        Self {
            input: None,
            mul: 0,
            add: n,
        }
    }

    fn op(self, op: Op, other: Self) -> Option<Self> {
        if self.input.is_some()
            && other.input.is_some()
            && (op == Op::Imul || self.input != other.input)
        {
            return None;
        }
        let (mul, add) = match op {
            Op::Iadd => (
                self.mul.wrapping_add(other.mul),
                self.add.wrapping_add(other.add),
            ),
            Op::Isub => (
                self.mul.wrapping_sub(other.mul),
                self.add.wrapping_sub(other.add),
            ),
            Op::Imul => (
                self.mul
                    .wrapping_mul(other.add)
                    .wrapping_add(self.add.wrapping_mul(other.mul)),
                self.add.wrapping_mul(other.add),
            ),
            _ => return None,
        };
        Some(Self {
            input: self.input.or(other.input),
            mul,
            add,
        })
    }

    // Java int 运算只取低 32 位，long 取低 64 位。组合时统一按 64 位回绕。
    fn repeat(self, mut n: i64) -> (i64, i64) {
        let (mut a, mut b) = (self.mul, self.add);
        let (mut mul, mut add) = (1i64, 0i64);
        while n > 0 {
            if n & 1 != 0 {
                mul = a.wrapping_mul(mul);
                add = a.wrapping_mul(add).wrapping_add(b);
            }
            b = a.wrapping_mul(b).wrapping_add(b);
            a = a.wrapping_mul(a);
            n >>= 1;
        }
        (mul, add)
    }
}

impl Loops {
    pub(super) fn fold_affine(&self, f: &mut Function, edge: Inst) -> Option<()> {
        let tail = f.inst_block(edge)?;
        let jump = &f.insts[edge].edges[0];
        let head = jump.block;
        let params = f.block_params(head);
        let fuel = *params.first()?;
        let mut expr = HashMap::new();
        let mut guards = Vec::new();
        let value = |map: &HashMap<Value, Linear>, v| {
            map.get(&v).copied().unwrap_or_else(|| {
                f.constant(v)
                    .map(Linear::constant)
                    .unwrap_or_else(|| Linear::var(v))
            })
        };
        // 只跟踪整数运算和块参数传递。任何读写、调用或其他控制流均保留原循环。
        for (b, side) in self.path(f, head, tail, None, true)? {
            let mut comparison = None;
            for i in f.block_insts(b) {
                let node = &f.insts[i];
                let arg = |n: usize| value(&expr, node.args[n]);
                match node.op {
                    Op::Iconst(_) | Op::Jump => (),
                    Op::Iadd | Op::Isub | Op::Imul => {
                        let result = arg(0).op(node.op, arg(1))?;
                        expr.insert(f.first_result(i), result);
                    }
                    Op::Icmp(cc) if f.value_type(node.args[0]) == I32 => {
                        comparison = Some((f.first_result(i), cc, arg(0), arg(1), node.args[1]));
                    }
                    Op::Brif => {
                        let (test, cc, a, b, rhs) = comparison?;
                        if node.args[0] != test {
                            return None;
                        }
                        guards.push((if side == 0 { cc } else { cc.complement() }, a, b, rhs));
                    }
                    _ => return None,
                }
            }
            if b != tail {
                let branch = &branches(f, b)?[side];
                for (&p, &v) in f.block_params(branch.block).iter().zip(&branch.args) {
                    expr.insert(p, value(&expr, v));
                }
            }
        }
        let &[(cc, idx, limit, bound), (IntCC::NotEqual, left, zero, _)] = guards.as_slice() else {
            return None;
        };
        if limit.input.is_some_and(|v| !params.contains(&v)) {
            return None;
        }
        let step = match cc {
            IntCC::SignedLessThan => 1,
            IntCC::SignedGreaterThan => -1,
            _ => return None,
        };
        let count = params.iter().position(|&p| idx == Linear::var(p))?;
        if count == 0
            || left
                != (Linear {
                    add: -1,
                    ..Linear::var(fuel)
                })
            || zero != Linear::constant(0)
        {
            return None;
        }
        let mut updates = Vec::new();
        for (slot, (&p, &v)) in params.iter().zip(&jump.args).enumerate() {
            let update = value(&expr, v);
            if slot == 0 {
                if update != left {
                    return None;
                }
            } else if slot == count {
                if update != (Linear { add: step, ..idx }) {
                    return None;
                }
            } else if update != Linear::var(p) {
                if update.input != Some(p) || !matches!(f.value_type(p), I32 | I64) {
                    return None;
                }
                updates.push((slot, update));
            }
            if update != Linear::var(p) && limit.input == Some(p) {
                return None;
            }
        }
        let start = jump.args.clone();
        let cur = f.at_bottom(tail);
        cur.remove_inst(edge);
        // 有符号上下界相减可能超出 int，先扩展。至少留一份预算给原安全点。
        let i = cur.sextend(I64, start[count]);
        let end = cur.sextend(I64, bound);
        let distance = if step == 1 {
            cur.isub(end, i)
        } else {
            cur.isub(i, end)
        };
        let available = cur.iadd_imm(start[0], -1);
        let budget = cur.sextend(I64, available);
        let remaining = cur.smin(distance, budget);
        // 包含已完成的一轮，分别推进 256 或 16 轮。剩余的短尾逐轮执行。
        for n in [255, 15] {
            let fast = f.create_block();
            let rest = f.create_block();
            let enough = f.icmp_imm(IntCC::SignedGreaterThanOrEqual, remaining, n);
            f.brif(enough, fast, &[], rest, &[]);
            f.switch_to_block(fast);
            let mut args = start.clone();
            args[0] = f.iadd_imm(args[0], -n);
            args[count] = f.iadd_imm(args[count], n * step);
            for &(slot, update) in &updates {
                let (mut mul, mut add) = update.repeat(n);
                if f.value_type(args[slot]) == I32 {
                    mul = i64::from(mul as i32);
                    add = i64::from(add as i32);
                }
                let mut x = args[slot];
                if mul != 1 {
                    x = f.imul_imm(x, mul);
                }
                if add != 0 {
                    x = f.iadd_imm(x, add);
                }
                args[slot] = x;
            }
            f.jump(head, &args);
            f.switch_to_block(rest);
        }
        f.jump(head, &start);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composed_updates_match_sequential_wrapping_math() {
        for (mul, add) in [(2, -11), (-7, 3), (0, 11), (1, i64::MAX), (i64::MIN, 5)] {
            let update = Linear {
                input: Some(0),
                mul,
                add,
            };
            for n in [0, 1, 15, 255, 4095] {
                let (a, b) = update.repeat(n);
                let x = -778899i64;
                let expected = (0..n).fold(x, |v, _| v.wrapping_mul(mul).wrapping_add(add));
                assert_eq!(x.wrapping_mul(a).wrapping_add(b), expected);
            }
        }
    }

    #[test]
    fn only_fold_pure_independent_updates_with_a_poll() {
        let mut f = Function::new();
        let [head, body, tail, exit] = std::array::from_fn(|_| block(&mut f));
        let [fuel, i, x, end] = std::array::from_fn(|_| f.append_block_param(head, I32));
        let test = f.at_bottom(head).icmp(IntCC::SignedLessThan, i, end);
        f.brif(test, body, &[], exit, &[]);
        let y = f.at_bottom(body).imul_imm(x, -5);
        let next = f.iadd_imm(y, 9);
        let advance = f.iadd_imm(i, 1);
        let left = f.iadd_imm(fuel, -1);
        let poll = f.icmp_imm(IntCC::NotEqual, left, 0);
        let check = f.brif(poll, tail, &[], exit, &[]);
        let edge = f.at_bottom(tail).jump(head, &[left, advance, next, end]);
        f.at_bottom(exit).return_(&[x]);

        let loops = Loops::default();
        f.insts[edge].edges[0].args[3] = advance;
        assert!(loops.fold_affine(&mut f, edge).is_none());
        f.insts[edge].edges[0].args[3] = end;
        f.insts[check].args[0] = x;
        assert!(loops.fold_affine(&mut f, edge).is_none());
        f.insts[check].args[0] = poll;
        let store = f.at_inst(check).store(x, i, 0);
        assert!(loops.fold_affine(&mut f, edge).is_none());
        f.remove_inst(store);
        assert!(loops.fold_affine(&mut f, edge).is_some());
        assert_eq!(f.inst_block(edge), None);
    }
}
