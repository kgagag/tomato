use super::*;
// 热方法直接从调用者的操作数栈取参数。机器码返回前保留原参数，回退时才能补建栈帧。
pub(crate) fn invoke(
    target: MethodIndex,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let method = space.method_at(target);
    let slot = match space.jit.as_ref().and_then(|j| j.method_state(target)) {
        Some(State::Interpreted) => return push_stack_frame(stack, method),
        Some(State::Compiled(slot)) => *slot,
        _ => {
            push_stack_frame(stack, method)?;
            return run(stack, heap, space, None);
        }
    };
    if stack.len() + 1 + MAX_INLINE_DEPTH >= MAX_STACK_FRAMES
        || log::log_enabled!(log::Level::Trace)
    {
        return push_stack_frame(stack, method);
    }
    // 首次编译从校验过的局部变量表记录参数类型。热调用按这个布局边校验边写槽，
    // 不匹配时保留原参数，交给 push_stack_frame 检查方法签名。
    let args = stack.last().unwrap().argument_slice(method)?;
    let mut jit = space.jit.take().unwrap();
    if jit.tiered {
        jit.promote(slot, space, heap);
    }
    let result = if slots::arguments(args, &jit.cache[slot].code.input, &mut jit.slots) {
        enter(
            &mut jit,
            stack,
            heap,
            space,
            slot,
            false,
            Start::Direct(args.len()),
        )
    } else {
        push_stack_frame(stack, space.method_at(target))
    };
    space.jit = Some(jit);
    result
}

// 方法入口与循环回跳共用编译器。OSR 只接收空操作数栈，保证从明确的循环边界进入。
pub(crate) fn run(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    loop_site: Option<LoopSite>,
) -> Result<(), Throwable> {
    let Some(mut jit) = space.jit.take() else {
        return Ok(());
    };
    let result = execute(&mut jit, stack, heap, space, loop_site);
    space.jit = Some(jit);
    result
}

fn execute(
    jit: &mut Jit,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    loop_site: Option<LoopSite>,
) -> Result<(), Throwable> {
    // 即使全部内联帧都要恢复，也不能突破 Java 的栈深上限。
    let stack_depth = stack.len();
    if stack_depth + MAX_INLINE_DEPTH >= crate::common::stack_frame::MAX_STACK_FRAMES {
        return Ok(());
    }
    let frame = stack.last_mut().unwrap();
    if !frame.op_stack.is_empty() || log::log_enabled!(log::Level::Trace) {
        return Ok(());
    }
    let Some(class) = space.classes.get(frame.class) else {
        return Ok(());
    };
    let Some(method) = class.method_info.get(frame.method_id as usize) else {
        return Ok(());
    };
    let loop_end = loop_site.map(|site| site.end);
    // 手工构造的帧可能没有方法编号，不能误用另一个方法的机器码。
    if loop_end.is_some()
        && !method.attributes.iter().any(
            |a| matches!(a, AttributeInfo::Code(c) if std::sync::Arc::ptr_eq(&c.body, &frame.body)),
        )
    {
        return Ok(());
    }
    // 普通调用直接用类编号和方法编号索引。只有循环还需要区分起止位置。
    let state = if let Some(site) = loop_site {
        jit.loops.entry(site).or_insert(State::Counting(0))
    } else {
        if frame.class >= jit.methods.len() {
            jit.methods.resize_with(frame.class + 1, Vec::new);
        }
        let methods = &mut jit.methods[frame.class];
        if frame.method_id as usize >= methods.len() {
            methods.resize_with(class.method_info.len(), || State::Counting(0));
        }
        &mut methods[frame.method_id as usize]
    };
    // 普通和分层编译共用热度计数。只在再次达到阈值时检查依赖，
    // 任一分支就绪即可重试，不必等未走过的分支也完成解析。
    if let State::Counting(count) | State::Waiting(count, _) = state {
        *count = count.saturating_add(if loop_end.is_some() {
            SAMPLE_INTERVAL.into()
        } else {
            1
        });
        if *count < jit.threshold {
            return Ok(());
        }
        if let State::Waiting(count, deps) = state {
            if !deps.iter().any(|d| d.ready(&space.classes, heap)) {
                *count = 0;
                return Ok(());
            }
            *state = State::Counting(0);
        }
    }
    let site = loop_site.map_or(
        Site::Method(MethodIndex {
            class_id: frame.class as u32,
            method_id: frame.method_id,
        }),
        Site::Loop,
    );
    let first = matches!(state, State::Counting(_) | State::Queued(_));
    let slot = if jit.tiered && first {
        let Some(slot) = jit.baseline(site, frame, space, heap) else {
            return Ok(());
        };
        slot
    } else if let State::Counting(_) = state {
        let end = loop_end.unwrap_or(frame.code.len());
        let shared = space
            .shared
            .code
            .entries
            .lock()
            .unwrap()
            .get(&site)
            .and_then(Weak::upgrade);
        if let Some(code) = shared {
            jit.install(site, code)
        } else {
            let start = jit.stats.as_ref().map(|_| std::time::Instant::now());
            let result = compiler::compile(
                jit.backend,
                frame,
                &space.classes,
                heap,
                end,
                loop_end.is_some(),
            );
            if let (Some(stats), Some(start)) = (&mut jit.stats, start) {
                let mut stats = stats.lock().unwrap();
                if let Ok(code) = &result {
                    stats.generated(code);
                }
                stats.compilation(
                    site,
                    result.as_ref().err().map(CompileError::reason),
                    start.elapsed(),
                    space,
                    jit.verbose,
                );
            }
            let c = match result {
                Ok(code) => code,
                Err(error) => {
                    *state = error.next_state();
                    return Ok(());
                }
            };
            let mut cache = space.shared.code.entries.lock().unwrap();
            let code = cache.get(&site).and_then(Weak::upgrade).unwrap_or_else(|| {
                let code = Arc::new(c);
                remember(&mut cache, site, &code);
                code
            });
            drop(cache);
            jit.install(site, code)
        }
    } else if let State::Compiled(slot) = *state {
        slot
    } else {
        return Ok(());
    };
    if jit.tiered {
        jit.promote(slot, space, heap);
    }
    let cached = &jit.cache[slot];
    let compiled = &cached.code;
    let slots = &mut jit.slots;
    if compiled.input.len() != frame.local.len() {
        if let Some(stats) = &mut jit.stats {
            stats.lock().unwrap().skipped += 1;
        }
        return Ok(());
    }
    for (i, &v) in frame.local.iter().enumerate() {
        if compiled.input[i] == Kind::Empty && loop_site.is_some() && !compiled.preserve_locals {
            continue;
        }
        if Kind::of(v) != Some(compiled.input[i]) {
            if let Some(stats) = &mut jit.stats {
                stats.lock().unwrap().skipped += 1;
            }
            return Ok(());
        }
        slots[i] = slots::pack(v);
    }
    enter(jit, stack, heap, space, slot, first, Start::Normal)
}

pub(super) enum Start {
    Normal,
    Direct(usize),
    Continue(ReturnAddress),
}

pub(super) fn enter(
    jit: &mut Jit,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    slot: usize,
    first: bool,
    start: Start,
) -> Result<(), Throwable> {
    let (site, compiled, direct_args, resume) = match &start {
        Start::Continue(addr) => (
            addr.site,
            &addr.code,
            None,
            addr.code.continuations[addr.index].entry,
        ),
        _ => {
            let cached = &jit.cache[slot];
            let args = if let Start::Direct(n) = start {
                Some(n)
            } else {
                None
            };
            (cached.site, &cached.code, args, 0)
        }
    };
    let slots = &mut jit.slots;
    let frame = stack.last().unwrap();
    let loop_end = match site {
        Site::Loop(site) => Some(site.end),
        Site::Method(_) => None,
    };
    let start_pc = if direct_args.is_some() { 0 } else { frame.pc };
    // 直接调用仍占用一层逻辑栈深，回退时一定要有空间恢复它。
    let stack_depth = stack.len() + usize::from(direct_args.is_some());
    // 重入点和 OSR 已有持锁的 Java 帧。新调用遇到竞争时，先交回解释器再等待。
    let guard = if compiled.lock_receiver && resume == 0 {
        let Some(guard) = calls::try_lock(space, frame.thread_object, slots[0] as u32) else {
            if direct_args.is_some() {
                push_stack_frame(stack, space.method_at(site.method()))?;
            }
            return Ok(());
        };
        Some(guard)
    } else {
        None
    };
    let mut context = Runtime::new(heap, space);
    if let Some(table) = &jit.direct {
        context.direct = table;
    }
    context.thread_object = frame.thread_object;
    // 先预留入口的内联帧。每次自调用还要容纳方法自身和它展开的所有 Java 帧。
    let room = crate::common::stack_frame::MAX_STACK_FRAMES - stack_depth;
    context.recursion_left = ((room - MAX_SELF_INLINE) / (1 + MAX_SELF_INLINE)).min(32) as u32;
    context.resume = resume;
    if !matches!(start, Start::Continue(_)) {
        context.tier = jit.cache[slot].tier.as_ref();
    }
    context.methods = &jit.methods;
    context.cache = &jit.cache;
    // 每次跨方法调用都要给被内联的帧预留恢复空间。
    context.links_left =
        ((room + 1) / (MAX_INLINE_DEPTH + 1) - 1).min(if jit.tiered { MAX_LINKS } else { 4 });
    let mut resumed = 0;
    let exit = loop {
        // SAFETY: 槽数在编译时检查。整个调用和暂停期间都持有模块的 Arc。
        let id = unsafe { (compiled.entry)(slots.as_mut_ptr(), heap, &mut context) };
        let Exit::Resume(frames, ResumeKind::Poll(Some(entry))) = &compiled.exits[id as usize]
        else {
            break id;
        };
        // 升级请求走原来的换代流程。多层机器码已分别保存现场，先统一去优化再交根。
        if !context.safepoint || frames.len() != 1 || !context.pending.is_empty() {
            break id;
        }
        frames[0].poll(heap, stack, site.method(), direct_args.is_some(), slots);
        // 安全点可能搬迁对象，不能再用旧引用查缓存。
        context.last_hash = (0, 0);
        context.last_class = None;
        context.safepoint = false;
        context.resume = *entry;
        context.reference_base = heap.jit_reference_base();
        context.epoch = heap.tlab_epoch();
        resumed += 1;
    };
    if let Some(stats) = &mut jit.stats {
        let mut stats = stats.lock().unwrap();
        stats.typed_calls += context.typed_calls;
        stats.polls += context.polls;
        stats.call_refills += context.call_refills;
        stats.poll_resumes += resumed;
        stats.poll_deopts += u64::from(context.safepoint);
        if let Some(cause) = context.missed {
            *stats.misses.entry(cause).or_default() += 1;
        }
        stats.executed(
            site,
            &compiled.exits[exit as usize],
            slots[SLOTS],
            context.pending.first(),
            space,
        );
    }
    let frame = stack.last().unwrap();
    // 刚安装时的首次执行，以及原地回退，均不计为复用。
    let reused = !first
        && !matches!(&compiled.exits[exit as usize], Exit::Resume(frames, _)
        if frames.len() == 1 && frames[0].pc == start_pc);
    if first
        && jit.verbose
        && !compiled
            .reported
            .swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        eprintln!(
            "[jit] executed {} {}.{}{} pc={}..{} bytes={} exit={}",
            if loop_end.is_some() { "loop" } else { "method" },
            frame.class_name,
            frame.method_name,
            frame.descriptor,
            frame.pc,
            loop_end.unwrap_or(frame.code.len()),
            compiled.size,
            match &compiled.exits[exit as usize] {
                Exit::Return(..) => "return",
                Exit::Resume(_, ResumeKind::LoopEnd) => "loop-end",
                Exit::Resume(..) => "resume",
            }
        );
    }
    // 机器码之间的调用和长循环也能升级。等这一批机器码全部退出后再发布。
    let mut promote = context.promote;
    let exit = &compiled.exits[exit as usize];
    // 首次优化可能早于某个分支的解析。只计真正退出的方法，不把整条调用链记为失配。
    if jit.tiered && promote.is_none() {
        let origin = if let Some(call) = context.pending.first() {
            Some((call.slot, call.exit))
        } else {
            (resume == 0).then_some((slot, exit))
        };
        if let Some((i, Exit::Resume(_, ResumeKind::Unsupported))) = origin {
            if jit.cache[i].tier.as_ref().is_some_and(|t| t.unsupported()) {
                promote = Some(i);
            }
        }
    }
    if jit.tiered && resume == 0 {
        let iterations = (LOOP_BUDGET as u64).saturating_sub(slots[SLOTS]) as u32;
        if iterations > 0
            && jit.cache[slot]
                .tier
                .as_ref()
                .is_some_and(|t| t.hot(iterations))
        {
            promote = Some(slot);
        }
    }
    if let Some(argc) = direct_args {
        if let Exit::Return(_, _, kind) = exit {
            if calls::return_to_caller(
                stack.last_mut().unwrap(),
                argc,
                &compiled.return_type.text,
                *kind,
                slots[0],
                heap,
                space,
            ) {
                drop(guard);
                jit.cache[slot].reused = true;
                if let Some(hot) = promote {
                    jit.promote(hot, space, heap);
                }
                return Ok(());
            }
        }
        // 遇到异常或未支持的字节码时恢复实际退出位置，不能重跑已执行的写操作。
        let Site::Method(target) = site else {
            unreachable!()
        };
        push_stack_frame(stack, space.method_at(target))?;
    }
    if let Some(guard) = guard {
        stack.last_mut().unwrap().method_lock = MethodLock::Held { _guard: guard };
    }
    let result = match exit {
        Exit::Resume(frames, _) => {
            continuation::save(stack.last_mut().unwrap(), compiled, site, frames);
            calls::restore(stack, space, frames, slots);
            // 子方法可能已经写入堆。按调用顺序恢复到实际退出位置，不能重跑 invoke。
            for call in context.pending.into_iter().rev() {
                call.resume(stack, space)?;
            }
            if context.safepoint {
                heap.roots.poll_slots(stack, None);
            }
            Ok(())
        }
        Exit::Return(pc, op, kind) => {
            let frame = stack.last_mut().unwrap();
            frame.pc = *pc;
            frame.instruction_pc = *pc;
            if let Some(k) = kind {
                frame.op_stack.push(k.unpack(slots[0]));
            }
            match op {
                0xb0 => opcode_return::areturn(stack, heap, space),
                0xb1 => opcode_return::_return(stack),
                _ => opcode_return::return_value(stack, *op),
            }
        }
    };
    if reused && resume == 0 {
        jit.cache[slot].reused = true;
    }
    if let Some(hot) = promote {
        jit.promote(hot, space, heap);
    }
    result
}
