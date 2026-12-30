use super::*;
impl Loops {
    // 找到从循环头回到跳转点的最短路径，优先选顺序执行的分支。限制编译时间和代码大小。
    pub(super) fn path(
        &self,
        f: &Function,
        head: Block,
        tail: Block,
        excluded: Option<(Block, usize)>,
        prefer_hot: bool,
    ) -> Option<Vec<(Block, usize)>> {
        let mut queue = VecDeque::from([head]);
        let mut from = HashMap::new();
        while let Some(b) = queue.pop_front() {
            // 不跨同步操作复用普通读写。调用者在循环外发布结果不影响内联的循环。
            if self.sync_blocks.contains(&b) {
                continue;
            }
            if b == tail {
                let mut path = vec![(tail, 0)];
                let mut at = tail;
                while at != head {
                    let (prev, side) = from[&at];
                    path.push((prev, side));
                    at = prev;
                }
                path.reverse();
                return Some(path);
            }
            if from.len() > 192 {
                return None;
            }
            let Some(exits) = branches(f, b) else {
                continue;
            };
            if f.block_insts(b).any(|i| {
                let op = f.insts[i].op;
                !matches!(op, Op::Jump | Op::Brif | Op::AtomicStore)
                    && !computation(op)
                    && !self.final_reads.contains(&i)
            }) {
                continue;
            }
            // 另一条路径只接受新键。查空位和插入由同一个内建提供，跳过覆盖分支。
            if !prefer_hot {
                if let Some(site) = self.inserts.get(&f.last_inst(b)?) {
                    if site.hit != head && !from.contains_key(&site.hit) {
                        from.insert(site.hit, (b, 0));
                        queue.push_back(site.hit);
                    }
                    continue;
                }
            }
            let dest = |i: usize| exits[i].block;
            let mut order = [0, 1];
            if exits.len() == 2 && Some(dest(1)) == f.next_block(b) {
                order.reverse();
            }
            for &side in &order[..exits.len()] {
                // 新增键时 put 返回 null。常量折叠已排除非空分支时，允许走空引用边。
                let known_null =
                    !prefer_hot && !self.inserts.is_empty() && excluded == Some((b, 1 - side));
                if excluded == Some((b, side))
                    || (!known_null && self.null_edges.get(&b) == Some(&side))
                    || (prefer_hot && self.cold_edges.get(&b) == Some(&side))
                {
                    continue;
                }
                let next = dest(side);
                if next != head && !from.contains_key(&next) && !self.misses.contains(&next) {
                    from.insert(next, (b, side));
                    queue.push_back(next);
                }
            }
        }
        None
    }

    pub(super) fn plan(
        &self,
        f: &Function,
        edge: Inst,
        versions: &[Value],
        dom: &DominatorTree,
        excluded: Option<(Block, usize)>,
        prefer_hot: bool,
    ) -> Option<Plan> {
        let tail = f.inst_block(edge)?;
        let jump = &branches(f, tail)?[0];
        let head = jump.block;
        let params = f.block_params(head);
        let path = self.path(f, head, tail, excluded, prefer_hot)?;
        let mut aliases: HashMap<_, _> = params.iter().map(|&v| (v, v)).collect();
        let mut version = None;
        let mut known = HashMap::new();
        let mut expressions = HashMap::new();
        let mut steps = Vec::new();
        let mut stores = Vec::new();
        let mut write = None;
        let mut insert_table = None;
        let mut replace = None;
        let mut reads = HashSet::new();
        let mut forwarded = false;
        let mut next = Vec::new();
        let mut acquire = HashSet::new();
        let mut chain: Option<Scan> = None;
        let mut identity = None;
        'path: for &(block, side) in &path {
            // 消去路径中间的块参数。循环外的值在原入口和新入口都必须可用。
            let resolve = |v, map: &HashMap<Value, Value>| {
                if let Some(&source) = map.get(&v) {
                    return Some(source);
                }
                let owner = match f.value_def(v) {
                    ValueDef::Result(i) => f.inst_block(i)?,
                    ValueDef::Param(b) => b,
                };
                (dom.dominates(owner, head)
                    && dom.dominates(owner, tail)
                    && !path.iter().any(|&(b, _)| b == owner))
                .then_some(v)
            };
            for inst in f.block_insts(block) {
                if steps.len() >= 512 {
                    return None;
                }
                use Op::*;
                let op = f.insts[inst].op;
                let args = f
                    .inst_args(inst)
                    .iter()
                    .map(|&v| resolve(v, &aliases))
                    .collect::<Option<Vec<_>>>()?;
                match op {
                    Jump => (),
                    Brif => {
                        if !prefer_hot {
                            if let Some(mut site) = self.inserts.get(&inst).copied() {
                                if insert_table.is_some() || chain.is_some() || side != 0 {
                                    return None;
                                }
                                for arg in &mut site.input {
                                    *arg = resolve(*arg, &aliases)?;
                                }
                                // 新增的返回值为 null，扫描链表后的预算由 search 给出。
                                aliases.extend(
                                    f.block_params(site.hit)
                                        .iter()
                                        .copied()
                                        .zip([site.output[1], resolve(site.null, &aliases)?]),
                                );
                                insert_table = Some(resolve(site.table, &aliases)?);
                                steps.push(Step::Search(Box::new(site)));
                                continue 'path;
                            }
                        }
                        if let Some(scan) = chain {
                            if scan.branch == inst {
                                if (side == 0) == scan.advance_if {
                                    return None;
                                }
                                steps.push(Step::Advance(
                                    args[0],
                                    scan.advance_if,
                                    resolve(scan.ptr, &aliases)?,
                                    scan.offset,
                                ));
                                chain = None;
                                continue;
                            }
                        }
                        if let Some(&[a, b]) = self.strings.get(&inst).filter(|_| side == 0) {
                            steps.push(Step::Equal(
                                args[0],
                                resolve(a, &aliases)?,
                                resolve(b, &aliases)?,
                            ));
                            continue;
                        }
                        if self.identity.get(&inst) == Some(&side) {
                            identity = Some((block, side));
                        }
                        let taken = side == 0;
                        match known.insert(args[0], taken) {
                            Some(previous) if previous != taken => {
                                // 短路径和内联实参矛盾。排除这条边再找一次，避免枚举所有组合。
                                if excluded.is_some() {
                                    return None;
                                }
                                return self.plan(
                                    f,
                                    edge,
                                    versions,
                                    dom,
                                    Some((block, side)),
                                    prefer_hot,
                                );
                            }
                            Some(_) => (),
                            None => steps.push(Step::Guard(args[0], taken)),
                        }
                    }
                    Select if known.contains_key(&args[0]) => {
                        let value = if known[&args[0]] { args[1] } else { args[2] };
                        aliases.insert(f.first_result(inst), value);
                    }
                    AtomicStore if self.replacements.contains_key(&inst) => {
                        if replace.is_some() {
                            return None;
                        }
                        replace = Some((inst, self.replacements[&inst], args[0], args[1]));
                    }
                    AtomicStore if self.int_fields.contains_key(&inst) => {
                        let pos = self.int_fields[&inst];
                        // 只接纳单次覆盖写。先读后写或还可能命中局部对象缓存时保留原循环。
                        if write.is_some()
                            || reads.contains(&pos)
                            || !self.misses.is_empty()
                            || !self.private.is_empty()
                        {
                            return None;
                        }
                        write = Some((inst, pos, args[0], args[1]));
                    }
                    AtomicStore => {
                        let same = resolve(*self.private.get(&inst)?, &aliases)?;
                        known.insert(same, true);
                        steps.push(Step::Guard(same, true));
                        stores.push((inst, args[0], args[1]));
                    }
                    _ if computation(op) || self.final_reads.contains(&inst) => {
                        let result = f.first_result(inst);
                        if op == StartBit
                            && self.links.contains(&args[1])
                            && aliases.contains_key(&args[1])
                        {
                            acquire.insert(f.value_def(args[1]).inst()?);
                            // 同一轮内通过已检查的引用槽读出，原起始位分支只需判空。
                            aliases.insert(result, args[1]);
                            continue;
                        }
                        if op == Icmp(IntCC::UnsignedLessThanOrEqual)
                            && f.reference_bounds.contains(&result)
                            && self.links.contains(&args[0])
                            && aliases.contains_key(&args[0])
                        {
                            known.insert(result, true);
                        }
                        // 提交前只允许继续读数组。后续字段读取可能依赖刚更新的值。
                        if (replace.is_some() || insert_table.is_some())
                            && matches!(op, AtomicLoad | Load(_, Memory::Java))
                        {
                            let &array = self.array_reads.get(&result)?;
                            // 反射可把 HashMap.table 暴露为 Object[]，不能提前读出插入前的桶。
                            if let Some(table) = insert_table {
                                steps.push(Step::Distinct(table, resolve(array, &aliases)?));
                            }
                        }
                        // 沿选定路径还原实参后，内联产生的重复寻址和检查才会显现。
                        // 仅在本轮复用；普通字段、数组元素和整个起始位图字仍逐次读取。
                        if matches!(
                            op,
                            Iconst(_)
                                | Iadd
                                | Ishl
                                | Ushr
                                | Uextend
                                | Icmp(_)
                                | Load(_, Memory::ReadOnly)
                                | StartBit
                        ) {
                            let key = (
                                op,
                                f.value_type(result),
                                args.first().copied(),
                                args.get(1).copied(),
                            );
                            if let Some(&old) = expressions.get(&key) {
                                if op != StartBit || known.get(&old) == Some(&true) {
                                    aliases.insert(result, old);
                                    continue;
                                }
                            }
                            expressions.insert(key, result);
                        }
                        if let Op::Icmp(cond) = f.insts[inst].op {
                            if let Some(value) = constant_comparison(f, cond, &args) {
                                known.insert(result, value);
                            }
                        }
                        if let Some(&pos) = self
                            .int_fields
                            .get(&inst)
                            .filter(|_| matches!(op, AtomicLoad | Load(_, Memory::Java)))
                        {
                            reads.insert(pos);
                            if let Some((_, field, value, ptr)) = write {
                                if field == pos {
                                    // LDAR 的地址已包含偏移，普通 LDR 则把字段偏移放在指令里。
                                    let offset = match op {
                                        Load(off, _) => off,
                                        _ => 0,
                                    };
                                    steps.push(Step::SameAddress(ptr, args[0], offset));
                                    aliases.insert(result, value);
                                    forwarded = true;
                                    continue;
                                }
                            }
                        }
                        if versions.contains(&result) && version.is_none() {
                            version = Some((inst, args[0]));
                        }
                        aliases.insert(result, result);
                        steps.push(Step::Compute(inst, args));
                    }
                    // 包括调用、分配、共享写入、同步和可能抛异常的运算。
                    _ => return None,
                }
            }
            let call = &branches(f, block)?[side];
            next = call
                .args
                .iter()
                .map(|&v| resolve(v, &aliases))
                .collect::<Option<Vec<_>>>()?;
            let target = call.block;
            aliases.extend(
                f.block_params(target)
                    .iter()
                    .copied()
                    .zip(next.iter().copied()),
            );
            if let Some(&scan) = self.chains.get(&target).filter(|_| target != head) {
                if chain.is_some() {
                    return None;
                }
                let params = [scan.cursor, scan.fuel];
                let args = [*aliases.get(&scan.cursor)?, *aliases.get(&scan.fuel)?];
                steps.push(Step::Chain(params, args));
                aliases.extend(params.map(|v| (v, v)));
                chain = Some(scan);
            }
        }

        // 回边传回原值的参数是不变量。依赖游标、累加器或执行预算的计算必须逐轮执行。
        let mut changing: HashSet<_> = params
            .iter()
            .zip(&next)
            .filter_map(|(&p, &n)| (p != n).then_some(p))
            .collect();

        if chain.is_some() || (insert_table.is_some() && replace.is_some()) {
            return None;
        }
        let table = replace.map(|(_, table, _, _)| table).or(insert_table);
        let mut lifted = 0;
        let mut varying_loads = 0;
        let mut indexed = false;
        for step in &steps {
            if let Step::Search(site) = step {
                changing.extend(site.output);
            }
            if let Step::Chain(params, _) = step {
                if !stores.is_empty() || write.is_some() {
                    return None;
                }
                changing.extend(params);
            }
            if let Step::Compute(i, args) = step {
                let load = matches!(
                    f.insts[*i].op,
                    Op::AtomicLoad | Op::Load(_, Memory::Java) | Op::StartBit
                );
                // 覆盖节点值不会改变已验证的桶数组。其他可变槽即使地址不变也逐轮读，
                // GC 状态也必须逐轮检查。
                let mutable = table.is_some_and(|table| {
                    matches!(f.insts[*i].op, Op::AtomicLoad | Op::Load(_, Memory::Java))
                        && f.first_result(*i) != table
                });
                if mutable
                    || f.insts[*i].op == Op::GcFlag
                    || args.iter().any(|v| changing.contains(v))
                {
                    let value = f.first_result(*i);
                    changing.insert(value);
                    varying_loads += usize::from(load);
                    indexed |= self.array_reads.contains_key(&value);
                } else if load || matches!(f.insts[*i].op, Op::Load(_, Memory::ReadOnly)) {
                    // 堆基址、起始位图和容量也能提到循环外，链式遍历不依赖数组下标。
                    lifted += 1;
                }
            }
        }
        if table.is_some() {
            if write.is_some()
                || !stores.is_empty()
                || version.is_some()
                || !self.final_reads.is_empty()
            {
                return None;
            }
            if let Some((inst, _, val, ptr)) = replace {
                steps.push(Step::Write(inst, val, ptr));
            }
        }
        if let Some((inst, _, val, ptr)) = write {
            // 版本变化需要整段回滚，不能与已经逐轮提交的写入混用。
            // 同偏移的读取必须实际命中同一地址，且读写地址均为本轮循环不变量。
            if version.is_some() || !self.final_reads.is_empty() || !forwarded {
                return None;
            }
            if steps.iter().any(|s| {
                matches!(s, Step::SameAddress(a, b, _) if changing.contains(a) || changing.contains(b))
            }) {
                return None;
            }
            // 直到本轮所有检查成功才提交。失败分支可以从本轮开头重试，不重放写入。
            steps.push(Step::Write(inst, val, ptr));
        }
        // 数组头可能已在循环外，逐项读取的短循环仍能合并下标检查、跳过冷分支。
        let read_only = stores.is_empty() && write.is_none() && table.is_none();
        // 含同步操作的方法只放开只读路径。延迟写回仍沿用原来的限制。
        if !read_only && !self.sync_blocks.is_empty() {
            return None;
        }
        let read_only_array = indexed && version.is_none() && read_only;
        // 查找和覆盖都包含多次类型检查。限制失败重试后允许更长的路径。
        let limit_retries = varying_loads > 1;
        let budget = if (read_only || table.is_some()) && limit_retries {
            MAX_GUARDED_LOOP_VALUES
        } else {
            SHORT_LOOP
        };
        if changing.len() > budget {
            return None;
        }
        if !read_only_array && stores.is_empty() && (varying_loads == 0 || lifted < 3) {
            return None;
        }
        // 延迟写回的地址必须始终指向同一实例的同一字段。
        if stores.iter().any(|(_, _, ptr)| changing.contains(ptr))
            || version.is_some_and(|(_, ptr)| changing.contains(&ptr))
        {
            return None;
        }
        let start = jump.args.clone();
        Some(Plan {
            acquire,
            identity,
            // 只读一个变化值的短路径，维护失败计数可能比直接再试更贵。
            limit_retries,
            replacement: replace.is_some(),
            insertion: insert_table.is_some(),
            read_only_array,
            version,
            head,
            steps,
            changing,
            stores,
            next,
            start,
        })
    }
}
