//! x86-64 的只读计数循环。把异常、重试和解释器恢复用到的变量留在原方法里。
//! 一次调用跑到首次检查失败或预算边界，返回从哪一项继续和当时的累加值。
use super::*;
use cranelift_codegen::ir::{types::I64, AbiParam};
use cranelift_module::Module;

struct Counted<'a> {
    index: Value,
    limit: Value,
    advance: Value,
    acc: Value,
    next: Value,
    inputs: Vec<Value>,
    body: Vec<&'a Step>,
}

impl Plan {
    // 只处理 i++ 和 loop_poll 生成的 --fuel != 0。其他步长、多个计数器仍用原循环。
    fn counted(&self, f: &Function, values: &Values) -> Option<Counted<'_>> {
        let params = f.dfg.block_params(self.head);
        let mut vars = params
            .iter()
            .copied()
            .zip(self.next.iter().copied())
            // 如果首轮和每次回跳都传入循环外的同一个值（如数组参数），它也不需要回传。
            .filter(|(p, n)| {
                self.changing.contains(p) && (values[p] != *n || values.contains_key(n))
            });
        let (fuel, left) = vars.next()?;
        if fuel != params[0] || f.dfg.value_type(fuel) != I32 {
            return None;
        }
        let (index, limit) = self.steps.iter().find_map(|s| match *s {
            Step::Range(v, end) => Some((v, end)),
            _ => None,
        })?;
        let (advance, acc, next) = match (vars.next()?, vars.next()?, vars.next()) {
            ((p, n), (a, value), None) if p == index => (n, a, value),
            ((a, value), (p, n), None) if p == index => (n, a, value),
            _ => return None,
        };
        let add = |param, result, delta| {
            self.steps.iter().any(|s| {
                let Step::Compute(i, args) = s else {
                    return false;
                };
                f.dfg.first_result(*i) == result
                    && f.dfg.insts[*i].opcode() == Opcode::Iadd
                    && args[0] == param
                    && integer(f, args[1]) == Some(delta)
            })
        };
        if !add(index, advance, 1)
            || !add(fuel, left, -1)
            || !matches!(f.dfg.value_type(acc), I32 | I64)
        {
            return None;
        }
        let poll = self.steps.iter().find_map(|s| match s {
            Step::Compute(i, args)
                if matches!(
                    f.dfg.insts[*i],
                    InstructionData::IntCompare {
                        cond: IntCC::NotEqual,
                        ..
                    }
                ) && args[0] == left
                    && integer(f, args[1]) == Some(0) =>
            {
                Some(f.dfg.first_result(*i))
            }
            _ => None,
        })?;

        // 合并上界后，旧比较和预算计算不再需要。逆向只保留累加值、读取和检查的依赖。
        let mut live = HashSet::from([next]);
        let mut body = Vec::new();
        let mut checked = false;
        for step in self.steps.iter().rev() {
            match step {
                Step::Range(v, end) if (*v, *end) == (index, limit) => continue,
                Step::Guard(v, true) if *v == poll => {
                    checked = true;
                    continue;
                }
                Step::Guard(v, _) => {
                    live.insert(*v);
                }
                Step::Compute(i, args) => {
                    if !live.remove(&f.dfg.first_result(*i))
                        && f.dfg.insts[*i].opcode() != Opcode::AtomicLoad
                    {
                        continue;
                    }
                    live.extend(args);
                }
                _ => return None,
            }
            body.push(step);
        }
        if !checked || live.contains(&fuel) {
            return None;
        }
        live.remove(&acc);
        live.remove(&index);
        let mut inputs: Vec<_> = live.into_iter().collect();
        inputs.sort_unstable();
        body.reverse();
        Some(Counted {
            index,
            limit,
            advance,
            inputs,
            acc,
            next,
            body,
        })
    }

    pub(super) fn outline(
        &self,
        f: &mut Function,
        at: Block,
        values: &Values,
        module: &mut JITModule,
    ) -> Option<Kernel> {
        let path = self.counted(f, values)?;
        let mut ctx = module.make_context();
        let mut args = path.build(f, values, &mut ctx.func)?;
        let id = module
            .declare_anonymous_function(&ctx.func.signature)
            .ok()?;
        let target = module.declare_func_in_func(id, f);
        // i + fuel 每轮不变。不能执行预算耗尽的那一轮，留给原来的安全点。
        // 两项都能执行才进入循环。无符号下界饱和到零，防止短尾回绕。
        let mut cur = FuncCursor::new(f).at_bottom(at);
        let stop = cur.ins().iadd(args[1], mapped(values, self.next[0]));
        let last = cur.ins().iadd_imm(stop, -1);
        let end = cur.ins().umin(last, path.limit);
        let one = cur.ins().iconst(I32, 1);
        let end = cur.ins().umax(end, one);
        args[2] = cur.ins().iadd_imm(end, -1);
        let call = cur.ins().call(target, &args);
        let mut resume = values.clone();
        let results = cur.func.dfg.inst_results(call);
        resume.insert(path.acc, results[0]);
        resume.insert(path.index, results[1]);
        let fuel = cur.ins().isub(stop, resume[&path.index]);
        let params = cur.func.dfg.block_params(self.head);
        resume.insert(params[0], fuel);
        let args: Vec<_> = params.iter().map(|p| resume[p].into()).collect();
        cur.ins().jump(self.head, &args);
        Some((id, Box::new(ctx)))
    }
}

impl Counted<'_> {
    // 原方法和循环使用独立的 SSA 编号。常量直接生成，重复的只读加载只传一次。
    fn inputs(
        &self,
        f: &Function,
        values: &Values,
        k: &mut Function,
        entry: Block,
        args: &mut Vec<Value>,
    ) -> Values {
        let mut regs = Values::new();
        let mut loads = HashMap::new();
        for &v in &self.inputs {
            let a = mapped(values, v);
            let ty = f.dfg.value_type(a);
            if let Some(n) = integer(f, a) {
                regs.insert(v, FuncCursor::new(k).at_bottom(entry).ins().iconst(ty, n));
                continue;
            }
            let mut capture = || {
                args.push(a);
                k.signature.params.push(AbiParam::new(ty));
                k.dfg.append_block_param(entry, ty)
            };
            if let ValueDef::Result(i, _) = f.dfg.value_def(a) {
                let data = f.dfg.insts[i];
                if let InstructionData::Load { flags, .. } = data {
                    if f.dfg.mem_flags[flags].readonly() {
                        regs.insert(v, *loads.entry((data, ty)).or_insert_with(capture));
                        continue;
                    }
                }
            }
            regs.insert(v, capture());
        }
        regs
    }

    fn build(&self, f: &Function, values: &Values, k: &mut Function) -> Option<Vec<Value>> {
        let entry = block(k);
        let head = block(k);
        k.dfg.mem_flags = f.dfg.mem_flags.clone();
        let ty = f.dfg.value_type(self.acc);
        k.signature.params.extend([ty, I32, I32].map(AbiParam::new));
        k.signature.returns.extend([ty, I32].map(AbiParam::new));
        let mut args = vec![
            mapped(values, self.next),
            mapped(values, self.advance),
            self.limit,
        ];
        let start = k.dfg.append_block_param(entry, ty);
        let first = k.dfg.append_block_param(entry, I32);
        let limit = k.dfg.append_block_param(entry, I32);
        let mut acc = k.dfg.append_block_param(head, ty);
        let mut index = k.dfg.append_block_param(head, I64);
        let mut cur = FuncCursor::new(k).at_bottom(entry);
        let first = cur.ins().uextend(I64, first);
        let limit = cur.ins().uextend(I64, limit);
        let mut regs = self.inputs(f, values, k, entry, &mut args);
        let mut at = head;
        for round in 0..2 {
            // 每轮保留独立的退出位置。第二项失败时，第一项的累加结果已经生效。
            let fail = block(k);
            k.layout.set_cold(fail);
            let mut cur = FuncCursor::new(k).at_bottom(fail);
            let cursor = cur.ins().ireduce(I32, index);
            cur.ins().return_(&[acc, cursor]);
            if round == 0 {
                let ok = block(k);
                let mut cur = FuncCursor::new(k).at_bottom(at);
                let test = cur.ins().icmp(IntCC::UnsignedLessThan, index, limit);
                cur.ins().brif(test, ok, &[], fail, &[]);
                at = ok;
            }
            regs.insert(self.acc, acc);
            regs.insert(
                self.index,
                FuncCursor::new(k).at_bottom(at).ins().ireduce(I32, index),
            );
            for step in &self.body {
                match step {
                    Step::Compute(i, operands) => {
                        let data = f.dfg.insts[*i];
                        let result = f.dfg.first_result(*i);
                        // 已经验证整对下标都在无符号 32 位范围内，可直接用 64 位寄存器寻址。
                        if data.opcode() == Opcode::Uextend
                            && operands[0] == self.index
                            && f.dfg.value_type(result) == I64
                        {
                            regs.insert(result, index);
                            continue;
                        }
                        let new = k.dfg.make_inst(data);
                        k.dfg.make_inst_results(new, f.dfg.ctrl_typevar(*i));
                        for (pos, &v) in operands.iter().enumerate() {
                            k.dfg.inst_args_mut(new)[pos] = *regs.get(&v)?;
                        }
                        k.layout.append_inst(new, at);
                        regs.insert(result, k.dfg.first_result(new));
                    }
                    Step::Guard(v, yes) => {
                        let ok = block(k);
                        let (t, e) = if *yes { (ok, fail) } else { (fail, ok) };
                        FuncCursor::new(k)
                            .at_bottom(at)
                            .ins()
                            .brif(*regs.get(v)?, t, &[], e, &[]);
                        at = ok;
                    }
                    _ => return None,
                }
            }
            acc = *regs.get(&self.next)?;
            index = FuncCursor::new(k).at_bottom(at).ins().iadd_imm(index, 1);
        }
        FuncCursor::new(k)
            .at_bottom(at)
            .ins()
            .jump(head, &[acc.into(), index.into()]);
        FuncCursor::new(k)
            .at_bottom(entry)
            .ins()
            .jump(head, &[start.into(), first.into()]);
        Some(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_merge_a_unit_stride_with_an_independent_poll() {
        let mut f = Function::new();
        let entry = block(&mut f);
        let head = block(&mut f);
        let array = f.dfg.append_block_param(entry, I32);
        let [fuel, base, sum, index] = std::array::from_fn(|_| f.dfg.append_block_param(head, I32));
        let mut cur = FuncCursor::new(&mut f).at_bottom(entry);
        let limit = cur.ins().iconst(I32, 64);
        let mut cur = cur.at_bottom(head);
        let next = cur.ins().iadd(sum, index);
        let advance = cur.ins().iadd_imm(index, 1);
        let stride_two = cur.ins().iadd_imm(index, 2);
        let left = cur.ins().iadd_imm(fuel, -1);
        let poll = cur.ins().icmp_imm(IntCC::NotEqual, left, 0);
        let compute = |v| {
            let i = f.dfg.value_def(v).inst().unwrap();
            Step::Compute(i, f.dfg.inst_args(i).to_vec())
        };
        let other_stride = compute(stride_two);
        let mut plan = Plan {
            head,
            changing: HashSet::from([fuel, base, sum, index]),
            steps: vec![
                Step::Range(index, limit),
                compute(next),
                compute(advance),
                compute(left),
                compute(poll),
                Step::Guard(poll, true),
            ],
            next: vec![left, array, next, advance],
            read_only_array: true,
            limit_retries: true,
            stores: vec![],
            version: None,
            start: vec![left, array, next, advance],
        };
        // 相同的外部数组在每个回跳处重新传入，不占用返回寄存器。
        let mut values = f
            .dfg
            .block_params(head)
            .iter()
            .copied()
            .zip(plan.start.iter().copied())
            .collect();
        let first = block(&mut f);
        let retry = block(&mut f);
        plan.iteration(&mut f, first, retry, &mut values);
        let path = plan.counted(&f, &values).unwrap();
        assert_eq!((path.index, path.acc), (index, sum));
        assert!(path.inputs.is_empty());

        let original = std::mem::replace(&mut plan.steps[2], other_stride);
        plan.next[3] = stride_two;
        assert!(plan.counted(&f, &values).is_none());
        plan.steps[2] = original;
        plan.next[3] = advance;
        plan.next[2] = left;
        assert!(plan.counted(&f, &values).is_none());
        plan.next[2] = next;
        plan.steps.pop();
        assert!(plan.counted(&f, &values).is_none());
    }
}
