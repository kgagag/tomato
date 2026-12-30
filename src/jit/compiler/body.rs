use super::*;
pub(super) fn backward(i: &Instruction) -> bool {
    i.dest.is_some_and(|x| x <= i.pc) || i.cases.iter().any(|&(_, x)| x <= i.pc)
}

pub(super) fn emit_body(
    f: &mut Function,
    out: &mut Output,
    program: &Program,
    body: &Body,
    mut r: Registers,
) -> Option<bool> {
    let (class, osr, end) = (body.class, body.osr, body.end);
    let (instructions, labels) = program.decode_body(body.code, body.start, end, osr)?;
    // 包装方法内联进来的循环沿用循环的调用策略，但不能重置整个方法的内联预算。
    let loop_start = instructions
        .iter()
        .flat_map(|i| {
            i.dest
                .into_iter()
                .chain(i.cases.iter().map(|c| c.1))
                .filter(|&dest| dest <= i.pc)
        })
        .min();
    let loop_body = program.optimized && (osr || loop_start.is_some());
    if loop_body {
        out.optimize_loop = true;
        if out.optimized && body.join.is_none() {
            out.remaining = 1536;
        }
    }
    if labels.len() > 128 {
        return None;
    }
    let local_live;
    let needed = if labels.is_empty() {
        &[][..]
    } else if let Some(live) = program.osr_live.filter(|_| osr) {
        live
    } else {
        local_live = liveness::analyze(body, &instructions)?;
        &local_live
    };
    // 未改写的参数在分支汇合后仍是同一个值。自递归还要识别参数的整数偏移。
    let mut fixed = Vec::new();
    // 重新进入机器码时，方法入口的 SSA 值已不可用。
    let can_resume = program.tiered && body.join.is_none() && out.recursive.is_none();
    let restart =
        |i: &Instruction| osr && matches!(i.op, 0xa7 | 0xc8) && i.dest == Some(body.start);
    let call_resume = can_resume
        && instructions
            .iter()
            .any(|i| matches!(i.op, 0xb6..=0xba | 0xc2 | 0xc3));
    let has_resume = call_resume
        || (body.join.is_none() && instructions.iter().any(|i| backward(i) && !restart(i)));
    // 暂停恢复时，只有无条件回到同一循环头的回跳才能共用数组检查。
    let can_hoist = !has_resume
        || (!osr
            && !call_resume
            && out.recursive.is_none()
            && instructions
                .iter()
                .filter(|i| backward(i))
                .all(|i| matches!(i.op, 0xa7 | 0xc8) && i.dest == loop_start));
    let mut array_entry = None;
    let mut written = Vec::new();
    if !labels.is_empty() && (!has_resume || loop_body) {
        written = last_writes(&instructions, r.locals.len())?;
    }
    if !labels.is_empty() && !has_resume {
        fixed.extend(r.locals.iter().copied().enumerate().filter(|(slot, reg)| {
            (reg.0 == Ref || (out.recursive.is_some() && !matches!(reg.0, Empty | Tail)))
                && written[*slot].is_none()
        }));
    }
    let mut live = true;
    let mut returns = false;
    let mut backedge = false;

    let mut skip = 0;
    let mut pending_cmp = None;
    for (pos, ins) in instructions.iter().enumerate() {
        if pos < skip {
            continue;
        }
        let pc = ins.pc;
        let op = ins.op;
        if labels.contains(&pc) {
            out.scalars.closed = true;
            if live
                && loop_body
                && can_hoist
                && labels.first() == Some(&pc)
                && out.labels.is_empty()
                && instructions[pos..].iter().any(|i| i.dest == Some(pc))
            {
                let mut code = &instructions[pos..];
                if has_resume {
                    // 循环结束后才访问的数组不需要恢复入口。
                    code = &code[..=code.iter().rposition(backward)?];
                }
                let lengths = r.loop_array_lengths(code, &written);
                if has_resume && lengths.iter().any(Option::is_some) {
                    array_entry = Some(out.loop_entry(f, &mut r, needed[pc - body.start])?);
                }
                out.hoist_arrays(f, &r, pc, lengths, &mut fixed);
            }
            if live {
                let (next, args) = out.edge(f, pc, &r, needed[pc - body.start])?;
                f.jump(next, &args);
            }
            let Some((b, params)) = out.labels.get(&pc) else {
                continue;
            };
            f.switch_to_block(*b);
            r = params.clone();
            if loop_body && matches!(op, 0x15 | 0x1a..=0x1d) {
                fill::emit(
                    f,
                    out,
                    program,
                    body.class,
                    &r,
                    &instructions[pos..],
                    needed[pc - body.start],
                )?;
            }
            for &(slot, reg) in &fixed {
                if r.locals[slot].0 == reg.0 {
                    r.locals[slot] = reg;
                }
            }
            live = true;
        }
        if !live {
            continue;
        }
        if backward(ins) {
            backedge |= ins.dest == Some(body.start);
            let entry = if restart(ins) { Some(0) } else { array_entry };
            out.loop_poll(f, &mut r, ins, entry, needed[pc - body.start])?;
        }
        if op == 0xb6
            && out.optimized
            && instructions
                .get(pos + 1)
                .is_some_and(|next| next.op == 0x53 && !labels.contains(&next.pc))
            && concat::store_join(f, out, program, body, &mut r, ins).is_some()
        {
            skip = pos + 2;
            continue;
        }
        if op == 0xb6
            && out.optimized
            && pos >= 2
            && concat::after_reset(
                program,
                body.class,
                &instructions[pos.saturating_sub(14)..pos],
            )
        {
            if let Some(count) =
                concat::emit(f, out, program, body, &mut r, &instructions[pos..], &labels)
            {
                skip = pos + count;
                continue;
            }
        }
        if op == 0xb6 && out.optimized && instructions.get(pos + 2).is_some_and(|i| i.op == 0xb6) {
            if let Some(count) =
                concat::append_chain(f, out, program, body, &mut r, &instructions[pos..], &labels)
            {
                skip = pos + count;
                continue;
            }
        }
        match op {
            0 => {}
            1..=0x14 => {
                // 内联方法直接返回 null 的分支通常比正常数据路径短。留给原循环处理。
                if out.optimize_loop
                    && op == 1
                    && body.join.is_some()
                    && instructions
                        .get(pos + 1)
                        .is_some_and(|next| next.op == 0xb0)
                {
                    out.loops.misses.push(f.current_block()?);
                }
                if let Some(reg) = constant(f, ins, class, program) {
                    if reg.0 == Ref && matches!(op, 0x12 | 0x13) {
                        let ty = match class.constant_pool.get(ins.arg as usize)? {
                            Cp::String(_) => "Ljava/lang/String;",
                            Cp::Class(_) => "Ljava/lang/Class;",
                            _ => return None,
                        };
                        out.known_types.insert(reg.1, ty.into());
                    }
                    r.stack.push(reg);
                } else {
                    if matches!(op, 0x12 | 0x13)
                        && matches!(
                            class.constant_pool.get(ins.arg as usize),
                            Some(Cp::String(_) | Cp::Class(_))
                        )
                    {
                        out.waiting
                            .push(Dependency::Literal(class.id, ins.arg as u16));
                    }
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                }
            }
            // 小方法有限展开，仍受总字节码预算限制。更深的递归调用自己的机器码。
            0xb6..=0xb8 if out.recursive.is_some() => {
                let saved = out.recursive.as_ref()?.nullable.len();
                if out.parents.len() >= crate::jit::MAX_SELF_INLINE || body.code.len() > 64 {
                    out.call_self(f, &mut r, pc)?;
                } else {
                    match inline(f, &mut r, out, program, body, ins)? {
                        Inline::Unavailable => out.call_self(f, &mut r, pc)?,
                        Inline::Exited => live = false,
                        Inline::Continue => {}
                    }
                }
                out.recursive.as_mut()?.nullable.truncate(saved);
            }
            0xba if program.tiered && out.lambda(f, &mut r, body, pc)? => {}
            0xc2 | 0xc3 => {
                let before = r.clone();
                let id = r.pop(Ref)?;
                let enter = op == 0xc2;
                out.monitor(f, &before, pc, id, enter);
                if enter && can_resume {
                    out.after_instruction(f, class, ins, &mut r, &before, true)?;
                    out.last_array = None;
                }
            }
            0xb6..=0xba if can_resume => {
                let before = r.clone();
                let exits = out.exits.len();
                let outcome = if op <= 0xb9 {
                    inline(f, &mut r, out, program, body, ins)?
                } else {
                    // 动态链接仍由解释器执行，成功才从下一条继续。
                    Inline::Unavailable
                };
                if matches!(outcome, Inline::Unavailable) {
                    out.spill(f, &before, pc, ResumeKind::Unsupported);
                }
                if exits != out.exits.len() || !matches!(outcome, Inline::Continue) {
                    out.after_instruction(
                        f,
                        class,
                        ins,
                        &mut r,
                        &before,
                        matches!(outcome, Inline::Continue),
                    )?;
                    out.last_array = None;
                }
            }
            0xb6..=0xb9 => match inline(f, &mut r, out, program, body, ins)? {
                Inline::Unavailable => {
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                }
                Inline::Exited => live = false,
                Inline::Continue => {}
            },
            0xb2..=0xb5 if op != 0xb3 || program.tiered => {
                let Some((field, k, volatile)) = Field::resolve(
                    program.classes,
                    class,
                    ins.arg as u16,
                    op,
                    body.constructor,
                    &mut out.waiting,
                ) else {
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                    continue;
                };
                if volatile {
                    out.loops.mark_sync(f);
                }
                out.field(f, &mut r, ins, field, k, volatile)?;
            }
            0xc0 | 0xc1 => {
                let name = class.class_name_at(ins.arg as u16)?;
                let Some((target, rank, _)) = component(program.classes, class, ins.arg as u16)
                else {
                    out.waiting.push(Dependency::Type(class.id, ins.arg as u16));
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                    continue;
                };
                let before = r.clone();
                let id = r.pop(Ref)?;
                if op == 0xc1 {
                    let done = if rank == 0 && class.loader.namespace() == 0 {
                        out.field_instanceof(f, id, target as usize)
                    } else {
                        None
                    };
                    out.access(
                        f,
                        &before,
                        pc,
                        Operation::InstanceOf(TypeCheck::new(name.clone(), class.loader)),
                        id,
                    );
                    let mut value = read(f, out.slots, 0, Int);
                    if let Some(done) = done {
                        f.jump(done, &[value.1]);
                        f.switch_to_block(done);
                        value.1 = f.block_params(done)[0];
                    }
                    r.stack.push(value);
                } else {
                    // 泛型集合返回的对象常和强转目标完全相同。子类、数组和 null 走完整检查。
                    let cast = Operation::Cast(TypeCheck::new(name.clone(), class.loader));
                    if program.optimized
                        && rank == 0
                        && !program.classes[target as usize].is_interface()
                    {
                        let slow = f.create_block();
                        let done = f.create_block();
                        let checked = out.receiver(f, &before, pc, id, target, Some(slow));
                        // 强转后紧跟字段读取或实例调用时传递偏移。
                        let reuse = instructions.get(pos + 1).is_some_and(|next| {
                            matches!(next.op, 0xb4 | 0xb6 | 0xb9) && !labels.contains(&next.pc)
                        });
                        if reuse {
                            let offset = f.append_block_param(done, I64);
                            out.last_cast = Some((
                                done,
                                Receiver {
                                    offset,
                                    ptr: None,
                                    ..checked
                                },
                            ));
                            f.jump(done, &[checked.offset]);
                        } else {
                            f.jump(done, &[]);
                        }
                        f.switch_to_block(slow);
                        out.access(f, &before, pc, cast, id);
                        if reuse {
                            // 子类也能通过强转，但仍须按实际类型分派。null 在调用处抛异常。
                            let unknown = f.iconst(I64, UNKNOWN_OFFSET);
                            f.jump(done, &[unknown]);
                        } else {
                            f.jump(done, &[]);
                        }
                        f.switch_to_block(done);
                    } else if out.optimized && rank == 0 && class.loader.namespace() == 0 {
                        // 接口无法按单个目标类号判断。沿用引用参数的带版本正向缓存。
                        let check = TypeCheck::new(format!("L{name};"), class.loader);
                        out.access(f, &before, pc, Operation::Descriptor(check), id);
                    } else {
                        out.access(f, &before, pc, cast, id);
                    }
                    r.stack.push(Reg(Ref, id));
                }
            }
            0xbb..=0xbd => {
                if op == 0xbb && out.optimized {
                    if let Some(count) =
                        concat::emit(f, out, program, body, &mut r, &instructions[pos..], &labels)
                    {
                        skip = pos + count;
                        continue;
                    }
                }
                let Some(operation) = program.allocation(class, ins, &mut out.waiting) else {
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                    continue;
                };
                if out.optimized {
                    if let Operation::Object(class) = operation {
                        let result = out.new_instance(f, &r, pc, class);
                        r.stack.push(result);
                        if r.depth() > body.max_stack as usize {
                            return None;
                        }
                        continue;
                    }
                }
                let before = r.clone();
                let len = if op == 0xbb {
                    f.iconst(I32, 0)
                } else {
                    r.pop(Int)?
                };
                let outer = match operation {
                    Operation::BasicArray(atype) => program.heap.outer_array_tag(0, atype, 1),
                    Operation::ReferenceArray { class, rank, atype } => {
                        program.heap.outer_array_tag(class, atype, rank)
                    }
                    _ => None,
                };
                let done = tlab::array(f, out, &operation, len);
                out.access(f, &before, pc, operation, len);
                let mut result = read(f, out.slots, 0, Ref);
                if let Some(done) = done {
                    f.jump(done, &[result.1]);
                    f.switch_to_block(done);
                    result = Reg(Ref, f.block_params(done)[0]);
                }
                if op != 0xbb {
                    out.fresh_arrays.insert(result.1, outer);
                }
                r.stack.push(result);
            }
            0xc5 => {
                let dims = *body.code.get(pc + 3)?;
                let Some((class_id, rank, atype)) =
                    component(program.classes, class, ins.arg as u16)
                else {
                    out.waiting.push(Dependency::Type(class.id, ins.arg as u16));
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                    continue;
                };
                if dims == 0 || dims > rank {
                    return None;
                }
                let first = r.stack.len().checked_sub(dims as usize)?;
                for (i, &value) in r.stack[first..].iter().enumerate() {
                    if value.0 != Int {
                        return None;
                    }
                    let length = bits(f, value);
                    f.store(length, out.slots, (i * 8) as i32);
                }
                let op = Operation::MultiArray {
                    class: class_id,
                    rank,
                    atype,
                    dims,
                };
                let zero = f.iconst(I32, 0);
                out.access(f, &r, pc, op, zero);
                r.stack.truncate(first);
                r.stack.push(read(f, out.slots, 0, Ref));
            }
            0xb3 | 0xbf | 0xba => {
                out.spill(f, &r, pc, ResumeKind::Unsupported);
                live = false;
            }
            0x15..=0x2d | 0x36..=0x4e => {
                local(&mut r, ins)?;
                if loop_body && !out.labels.is_empty() && matches!(op, 0x19 | 0x2a..=0x2d) {
                    let (_, slot) = local_slot(ins);
                    // 只给检查缓存提供候选，重入和分支合并后仍使用当前的对象引用。
                    if written[slot].is_none()
                        || loop_start.is_some_and(|head| pc >= head && written[slot] < Some(head))
                    {
                        let id = r.stack.last()?.1;
                        // 内联方法没改写参数，但外层每轮可能传入不同的数组元素。
                        if body.join.is_none() || !out.loops.array_reads.contains_key(&id) {
                            out.guards.stable.insert(id);
                        }
                    }
                }
            }

            0x2e..=0x35 | 0x4f..=0x56 | 0xbe => out.array(f, &mut r, ins)?,
            0x57 | 0x59 => {
                let top = *r.stack.last()?;
                if top.0.wide() {
                    return None;
                }
                if op == 0x57 {
                    r.stack.pop();
                } else {
                    r.stack.push(top);
                }
            }
            0x5a | 0x5b | 0x5d | 0x5e => {
                let width = if op < 0x5c { 1 } else { 2 };
                let below = if matches!(op, 0x5a | 0x5d) { 1 } else { 2 };
                r.duplicate(width, below)?;
            }
            0x58 | 0x5c => {
                let n = r.stack.len();
                let count = if r.stack.last()?.0.wide() {
                    1
                } else {
                    if r.stack.get(n.checked_sub(2)?)?.0.wide() {
                        return None;
                    }
                    2
                };
                if op == 0x58 {
                    r.stack.truncate(n - count);
                } else {
                    r.stack.extend_from_within(n - count..);
                }
            }
            0x5f => {
                let n = r.stack.len();
                if n < 2 || r.stack[n - 2..].iter().any(|x| x.0.wide()) {
                    return None;
                }
                r.stack.swap(n - 1, n - 2);
            }
            0x60..=0x83 => math(f, &mut r, ins, out)?,
            0x84 => {
                let i = (ins.arg as u32 >> 16) as usize;
                let v = f.iadd_imm(r.get(i, Int)?, ins.arg as i16 as i64);
                r.set(i, Reg(Int, v))?;
            }
            // 可能从别处进入的 if 和带安全点的回跳都需要真实的 Java 栈状态。
            0x94..=0x98
                if instructions.get(pos + 1).is_some_and(|next| {
                    matches!(next.op, 0x99..=0x9e) && !labels.contains(&next.pc) && !backward(next)
                }) =>
            {
                pending_cmp = Some(op)
            }
            0x85..=0x98 => convert(f, &mut r, op)?,
            0x99..=0xa6 | 0xc6 | 0xc7 => {
                let test = match pending_cmp.take() {
                    Some(cmp) => compare_branch(f, &mut r, cmp, op)?,
                    None => condition(f, &mut r, op)?,
                };
                let target = ins.dest?;
                let (taken, args) = out.branch_target(f, target, &r, body, needed)?;
                let next = f.create_block();
                if out.optimize_loop {
                    let block = f.current_block()?;
                    if matches!(op, 0xc6 | 0xc7) {
                        out.loops.null_edges.insert(block, usize::from(op == 0xc7));
                    } else if let Some(side) = program
                        .classes
                        .branches
                        .as_ref()
                        .and_then(|p| p.cold_side(class.id, body.method_id, pc))
                    {
                        out.loops.cold_edges.insert(block, side);
                    }
                }
                let branch = f.brif(test, taken, &args, next, &[]);
                if loop_body && matches!(op, 0xa5 | 0xa6) {
                    out.loops.identity.insert(branch, usize::from(op == 0xa6));
                }
                if loop_body && target > pc && r.stack.is_empty() && matches!(op, 0x99..=0xa6) {
                    out.record_scan(f, program, body, &instructions, branch, pos);
                }
                out.fallthrough(f.current_block()?, next);
                f.switch_to_block(next);
            }
            0xaa | 0xab => {
                let key = r.pop(Int)?;
                let mut target = |pc| {
                    let (block, args) = out.branch_target(f, pc, &r, body, needed)?;
                    Some(BlockCall { block, args })
                };
                let default = target(ins.dest?)?;
                let mut cases = Vec::with_capacity(ins.cases.len());
                for &(case, dest) in &ins.cases {
                    cases.push((case, target(dest)?));
                }
                if op == 0xaa && cases.len() > 4 {
                    let index = f.iadd_imm(key, -i64::from(cases[0].0));
                    let inside = f.icmp_imm(IntCC::UnsignedLessThan, index, cases.len() as i64);
                    let table = f.create_block();
                    f.brif(inside, table, &[], default.block, &default.args);
                    f.switch_to_block(table);
                    let jump = f.emit(Op::JumpTable, &[index], &[]);
                    f.insts[jump].edges = cases.into_iter().map(|(_, edge)| edge).collect();
                } else {
                    lookup(f, key, &cases, &default);
                }
                live = false;
            }
            0xa7 | 0xc8 => {
                let target = ins.dest?;
                let (dest, args) = out.branch_target(f, target, &r, body, needed)?;
                let edge = f.jump(dest, &args);
                if target >= body.start && target < pc {
                    out.loops.backedges.push((out.parents.len(), edge));
                }
                live = false;
            }
            0xac..=0xb1 if osr => {
                // 循环可能直接 return。保留返回值，让解释器按原指令弹帧和解锁。
                out.spill(f, &r, pc, ResumeKind::LoopEnd);
                live = false;
            }
            0xac..=0xb1 => {
                returns = true;
                // 内联和机器码之间直接调用都可能不经过解释器的 return。
                // 没有实例 final 字段的类（尤其是 Object）不需要冻结。
                if body.constructor
                    && class.field_info.values().any(|field| {
                        use crate::classfile::class::FieldAccessFlag as Flag;
                        Flag::Final.is_set(field.access_flag)
                            && !Flag::Static.is_set(field.access_flag)
                    })
                {
                    f.fence();
                }
                if let Some((join, ret)) = body.join {
                    inline_return(f, out, &r, ins, join, ret, class.loader)?;
                    live = false;
                    continue;
                }
                // 直接返回不再经过 Rust。先验证实际返回种类和引用，失败则在 return 恢复。
                if out.typed && (out.optimized || out.recursive.is_some()) {
                    let method = class.method_info.get(body.method_id as usize)?;
                    let ret = method.descriptor.rsplit_once(')')?.1;
                    if op == 0xb1 {
                        if ret != "V" {
                            return None;
                        }
                    } else if Kind::descriptor(ret)? != TYPES[(op - 0xac) as usize] {
                        return None;
                    } else if op == 0xb0 {
                        let Reg(Ref, value) = *r.stack.last()? else {
                            return None;
                        };
                        out.access(
                            f,
                            &r,
                            pc,
                            Operation::Descriptor(TypeCheck::new(ret, class.loader)),
                            value,
                        );
                    }
                }
                let (result, value) = if op == 0xb1 {
                    (None, None)
                } else {
                    let k = TYPES[(op - 0xac) as usize];
                    let v = bits(f, Reg(k, r.pop(k)?));
                    (Some(k), Some(v))
                };
                if !r.stack.is_empty() {
                    return None;
                }
                // 正常返回的短循环也要累计回跳，否则每次只算一次方法调用。
                if program.tiered && !program.optimized {
                    let remaining = f.uextend(I64, r.fuel);
                    f.store(remaining, out.slots, (SLOTS * 8) as i32);
                }
                out.finish(f, Exit::Return(pc, op, result), value);
                live = false;
            }
            _ => return None,
        }
        if r.depth() > body.max_stack as usize {
            return None;
        }
    }
    if live {
        // do-while 尾部的条件跳转可以直接落到循环之后。
        if !osr || end >= body.code.len() {
            return None;
        }
        out.spill(f, &r, end, ResumeKind::LoopEnd);
    }
    if let Some((block, regs)) = out.labels.get(&end).cloned() {
        if !osr || end >= body.code.len() {
            return None;
        }
        f.switch_to_block(block);
        out.spill(f, &regs, end, ResumeKind::LoopEnd);
    }
    if out
        .labels
        .values()
        .any(|(block, _)| !f.is_block_inserted(*block))
    {
        return None;
    }
    Some(if osr { backedge } else { returns })
}
