use super::*;
fn limit_retries(f: &mut Function, edge: Inst, first: Block, retry: Block) -> (Variable, Value) {
    // 只在原循环回跳时尝试。连续失败后降低尝试频率，数据变化时仍有机会恢复。
    // 计数放在当前调用的栈上，线程间不共享，快速路径的重复轮次不读写它。
    const MISS_LIMIT: i64 = 8;
    const PROBE_INTERVAL: i64 = 16;
    let misses = f.declare_var(I32);
    let entry = f.entry_block().unwrap();
    let init = f.at_first_inst(entry);
    let zero = init.iconst(I32, 0);
    init.def_var(misses, zero);
    let cur = f.at_inst(edge);
    let count = cur.use_var(misses);
    let normal = cur.icmp_imm(IntCC::UnsignedLessThan, count, MISS_LIMIT);
    let remainder = cur.band_imm(count, PROBE_INTERVAL - 1);
    let probe = cur.icmp_imm(IntCC::Equal, remainder, 0);
    let attempt = cur.bor(normal, probe);
    f.redirect(edge, Some((attempt, retry)), first);
    let cur = f.at_bottom(retry);
    let failed = cur.iadd_imm(count, 1);
    cur.def_var(misses, failed);
    (misses, zero)
}

impl Plan {
    // 返回首轮失败时的回跳。它携带原始参数，尚未提交任何写入，可接一条只读备选路径。
    pub(super) fn emit(
        mut self,
        f: &mut Function,
        edge: Inst,
        outline: Option<usize>,
        deferred: &mut Deferred,
    ) -> (Inst, Option<Function>) {
        // 删除起始位检查时，由引用槽本身承担 acquire。复制循环前统一处理。
        for &inst in &self.acquire {
            debug_assert!(matches!(
                f.insts[inst].op,
                Op::Load(0, Memory::Java) | Op::AtomicLoad
            ));
            f.insts[inst].op = Op::AtomicLoad;
        }
        let params = f.block_params(self.head).to_vec();
        let mut values: Values = params
            .iter()
            .copied()
            .zip(self.start.iter().copied())
            .collect();
        let first = block(f);
        let retry = block(f);
        f.set_cold_block(retry);

        let counter = if self.insertion {
            f.redirect(edge, None, first);
            None
        } else if self.replacement {
            // 连续插入时不要反复试探更新路径。首个参数是已有的回跳预算，避免另设栈计数器。
            let skip = f.at_inst(edge).band_imm(self.start[0], 31);
            let node = &mut f.insts[edge];
            node.op = Op::Brif;
            node.args = vec![skip];
            node.edges.push(BlockCall {
                block: first,
                args: vec![],
            });
            None
        } else if self.limit_retries {
            Some(limit_retries(f, edge, first, retry))
        } else {
            f.redirect(edge, None, first);
            None
        };
        let original = &self.start;
        let retry_edge = f.at_bottom(retry).jump(self.head, original);

        // 快速路径的首轮严格按原顺序执行。只有通过所有检查才能复用本轮的不变量。
        let end = self.iteration(f, first, retry, &mut values, deferred);
        if let Some((misses, zero)) = counter {
            f.at_bottom(end).def_var(misses, zero);
        }
        let steps = std::mem::take(&mut self.steps);
        self.steps = bounds::simplify(f, end, steps, &values, &self.changing);
        if let Some(index) =
            outline.filter(|_| self.read_only_array && self.steps.len() <= SHORT_LOOP)
        {
            if let Some(kernel) = self.outline(f, end, &values, index) {
                return (retry_edge, Some(kernel));
            }
        }
        let repeat = block(f);
        let exit = block(f);
        f.set_cold_block(exit);
        let mut carried = Vec::new();
        let mut inputs = Vec::new();
        for (&param, &next) in params.iter().zip(&self.next) {
            // 每次都传入同一个循环外的值时，直接沿用首轮值，避免回跳时反复写栈。
            if self.changing.contains(&param)
                && (values[&param] != next || values.contains_key(&next))
            {
                let ty = f.value_type(param);
                let reg = f.append_block_param(repeat, ty);
                inputs.push((param, reg));
                carried.push(next);
            }
        }
        // 上次写入的值往往就是本轮游标，尽量复用已有的循环参数。
        let mut writes = Vec::new();
        for &(inst, value, ptr) in &self.stores {
            let last = match carried.iter().position(|&v| v == value) {
                Some(i) => f.block_params(repeat)[i],
                None => {
                    carried.push(value);
                    let ty = f.value_type(value);
                    f.append_block_param(repeat, ty)
                }
            };
            writes.push((inst, last, mapped(&values, ptr)));
        }
        let back = |f: &mut Function, at, values: &Values| {
            let args: Vec<_> = carried.iter().map(|&v| mapped(values, v)).collect();
            f.at_bottom(at).jump(repeat, &args);
        };
        back(f, end, &values);
        values.extend(inputs);

        // 当前轮失败时只提交之前完整执行的轮次，不能把失败处之前的自增再执行一次。
        let commit = self.validate_version(f, exit, retry, &values);
        for (inst, last, ptr) in writes {
            copy(f, commit, inst, [last, ptr].into_iter());
        }
        let args: Vec<_> = params.iter().map(|p| values[p]).collect();
        f.at_bottom(commit).jump(self.head, &args);
        let mut end = self.iteration(f, repeat, exit, &mut values, deferred);
        // 只展开短的只读路径。第二轮直接用第一轮算出的值，仍逐轮检查边界和暂停请求。
        if self.read_only_array && self.steps.len() <= SHORT_LOOP {
            // 先同时取出所有新值，避免交换两个局部变量时覆盖旧值。
            let next: Vec<_> = self.next.iter().map(|&v| mapped(&values, v)).collect();
            values.extend(params.iter().copied().zip(next));
            // 第二轮失败时第一轮已完成，从第二轮开头走原代码。
            let fail = block(f);
            f.set_cold_block(fail);
            let args: Vec<_> = params.iter().map(|p| values[p]).collect();
            f.at_bottom(fail).jump(self.head, &args);
            end = self.iteration(f, end, fail, &mut values, deferred);
        }
        back(f, end, &values);
        (retry_edge, None)
    }

    // 类定义版本只增不减。若别的线程在此期间定义了类，丢弃寄存器中的结果，按原路径重试。
    fn validate_version(
        &self,
        f: &mut Function,
        exit: Block,
        retry: Block,
        values: &Values,
    ) -> Block {
        let Some((load, ptr)) = self.version else {
            return exit;
        };
        let before = values[&f.first_result(load)];
        let read = copy(f, exit, load, [mapped(values, ptr)].into_iter());
        let after = f.first_result(read);
        let commit = block(f);
        let cur = f.at_bottom(exit);
        let same = cur.icmp(IntCC::Equal, before, after);
        cur.brif(same, commit, &[], retry, &[]);
        commit
    }

    pub(super) fn iteration(
        &self,
        f: &mut Function,
        mut at: Block,
        fail: Block,
        values: &mut Values,
        deferred: &mut Deferred,
    ) -> Block {
        let mut chain = None;
        let mut insertion = None;
        for step in &self.steps {
            let (test, yes) = match step {
                Step::Compute(i, args) => {
                    let new = copy(f, at, *i, args.iter().map(|&v| mapped(values, v)));
                    values.insert(f.first_result(*i), f.first_result(new));
                    continue;
                }
                Step::Chain(params, args) => {
                    let scan = block(f);
                    f.at_bottom(at)
                        .jump(scan, &args.map(|arg| mapped(values, arg)));
                    for &v in params {
                        values.insert(v, f.append_block_param(scan, I32));
                    }
                    chain = Some((scan, values[&params[1]]));
                    at = scan;
                    continue;
                }
                Step::Advance(test, advance_if, ptr, offset) => {
                    // 只有读链接字段的分支可以直接回跳。预算耗尽或遇到其他检查失败时重走原路径。
                    let (scan, fuel) = chain.take().unwrap();
                    let advance = block(f);
                    let matched = block(f);
                    let (yes, no) = if *advance_if {
                        (advance, matched)
                    } else {
                        (matched, advance)
                    };
                    f.at_bottom(at)
                        .brif(mapped(values, *test), yes, &[], no, &[]);
                    let link = f
                        .at_bottom(advance)
                        .iadd_imm(mapped(values, *ptr), i64::from(*offset));
                    let next = f.load(I32, Memory::Java, link, 0);
                    let left = f.iadd_imm(fuel, -1);
                    f.brif(left, scan, &[next, left], fail, &[]);
                    at = matched;
                    continue;
                }
                Step::Search(site) => {
                    let pass = block(f);
                    let mut site = **site;
                    site.input = site.input.map(|v| mapped(values, v));
                    for p in &mut site.output {
                        let param = f.append_block_param(pass, f.value_type(*p));
                        values.insert(*p, param);
                        *p = param;
                    }
                    insertion = Some((site, at, pass));
                    at = pass;
                    continue;
                }
                Step::Distinct(a, b) => (
                    f.at_bottom(at)
                        .icmp(IntCC::NotEqual, mapped(values, *a), mapped(values, *b)),
                    true,
                ),
                Step::Equal(test, a, b) => {
                    let pass = block(f);
                    let start = f.create_block();
                    f.at_bottom(at)
                        .brif(mapped(values, *test), pass, &[], start, &[]);
                    deferred.comparisons.push(StringCompare {
                        start,
                        left: mapped(values, *a),
                        right: mapped(values, *b),
                        pass,
                        fail,
                    });
                    at = pass;
                    continue;
                }
                Step::Guard(v, yes) => (mapped(values, *v), *yes),
                Step::SameAddress(a, b, offset) => {
                    let cur = f.at_bottom(at);
                    let read = cur.iadd_imm(mapped(values, *b), i64::from(*offset));
                    (cur.icmp(IntCC::Equal, mapped(values, *a), read), true)
                }
                Step::Write(inst, value, ptr) => {
                    copy(
                        f,
                        at,
                        *inst,
                        [mapped(values, *value), mapped(values, *ptr)].into_iter(),
                    );
                    continue;
                }
                Step::Range(index, limit) => {
                    let cur = f.at_bottom(at);
                    (
                        cur.icmp(IntCC::UnsignedLessThan, mapped(values, *index), *limit),
                        true,
                    )
                }
            };
            let cont = block(f);
            let (t, e) = if yes { (cont, fail) } else { (fail, cont) };
            f.at_bottom(at).brif(test, t, &[], e, &[]);
            at = cont;
        }
        // 最后一步才允许分配并写入。每轮至多一处插入，失败边仍指向本轮起点。
        if let Some((site, search, vacant)) = insertion {
            let done = block(f);
            deferred.inserts.push(PendingInsert {
                site,
                search,
                vacant,
                commit: at,
                done,
                fail,
            });
            return done;
        }
        at
    }
}
