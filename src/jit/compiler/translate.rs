use super::*;
pub(super) fn translate(
    f: &mut Function,
    frame: &StackFrame,
    program: &Program,
    recursive: Option<recursion::DirectCall>,
    (end, osr): (usize, bool),
    typed: bool,
    input: &mut [Kind],
) -> Result<Translation, CompileError> {
    let class = program.classes.get(frame.class).ok_or("missing-class")?;
    let entry = f.create_block();
    f.append_block_params_for_function_params(entry);
    f.switch_to_block(entry);
    let start = f.create_block();
    let dispatch = f.create_block();
    f.jump(dispatch, &[]);
    f.switch_to_block(start);

    let optimized = program.tiered && program.optimized;
    let mut out = Output {
        waiting: Vec::new(),
        typed,
        optimized,
        concurrent_gc: program.heap.concurrent().is_some(),
        classes: program.classes,
        optimize_loop: false,
        guards: Default::default(),
        loops: Default::default(),
        scalars: Default::default(),
        last_field: None,
        last_cast: None,
        last_array: None,
        loop_arrays: HashMap::new(),
        known_types: HashMap::new(),
        fresh_arrays: HashMap::new(),
        fresh: HashMap::new(),

        recursive,
        slots: f.block_params(entry)[0],
        heap: f.block_params(entry)[1],
        table: f.block_params(entry)[2],
        operations: vec![],
        parents: vec![],
        remaining: if optimized {
            512
        } else if program.tiered {
            160
        } else {
            1536
        },
        returns: Default::default(),
        exits: vec![],
        labels: HashMap::new(),
    };
    let mut parameter = 3;
    let r = Registers {
        locals: input
            .iter()
            .enumerate()
            .map(|(i, &k)| {
                if !typed {
                    return read(f, out.slots, i, k);
                }
                if matches!(k, Empty | Tail) {
                    return Reg(k, out.slots);
                }
                let v = f.block_params(entry)[parameter];
                parameter += 1;
                Reg(k, v)
            })
            .collect(),
        stack: vec![],
        fuel: f.iconst(I32, crate::jit::LOOP_BUDGET),
    };
    if out.recursive.as_ref().is_some_and(|call| call.objects) {
        out.check_recursive_args(f, &r, class, frame.method_id)
            .ok_or("recursive-input")?;
    }
    let body = Body {
        method_id: frame.method_id,
        handlers: program.handlers,
        class,
        code: &frame.code,
        max_stack: frame.max_stack,
        start: frame.pc,
        end,
        osr,
        constructor: frame.method_name == "<init>",
        join: None,
    };
    if !emit_body(f, &mut out, program, &body, r).ok_or("translation")? {
        if !out.waiting.is_empty() {
            return Err(CompileError::Waiting(out.waiting.into()));
        }
        return Err(CompileError::Unsupported(if osr {
            "no-backedge"
        } else {
            "no-return"
        }));
    }
    // OSR 每次都从循环头进入，入口类型检查只需要覆盖循环头实际接收的值。
    if osr {
        let (_, header) = out.labels.get(&frame.pc).ok_or("no-backedge")?;
        for (kind, reg) in input.iter_mut().zip(&header.locals) {
            *kind = reg.0;
        }
    }
    f.switch_to_block(dispatch);
    if let Some(call) = &out.recursive {
        call.initialize(f);
    }
    out.guards.initialize(f);
    out.scalars.initialize(f);
    out.returns.dispatch(f, start, out.table);

    let eliminated = if !out.loops.sync_blocks.is_empty() {
        0
    } else {
        objects::eliminate(f, &out.fresh, out.classes)
    };
    let mut optimized = crate::jit::stats::Optimizations::default();
    let kernels = if program.optimized {
        optimized.references = f.reuse_reference_checks();
        let mut kernels = out.loops.optimize(f, &out.guards.versions);
        optimized.candidates = out.loops.backedges.len();
        optimized.paths = out.loops.optimized;
        optimized.kernels = kernels.len();
        let deferred = std::mem::take(&mut out.loops.deferred);
        for i in deferred.inserts {
            f.switch_to_block(i.search);
            i.site.search(f, &out, i.vacant, i.fail);
            f.switch_to_block(i.commit);
            i.site.commit(f, &out, i.fail);
            f.jump(i.done, &[]);
        }
        // 只在两个确切的短 String 内容相同时继续。不同内容、其他类型仍从本轮开头重试。
        for c in deferred.comparisons {
            f.switch_to_block(c.start);
            f.set_cold_block(c.start);
            intrinsics::short_string_equals(f, &out, c.left, c.right, c.pass, c.fail, c.fail);
        }
        f.fold_addresses();
        for k in &mut kernels {
            k.fold_addresses();
        }
        kernels
    } else {
        Vec::new()
    };
    Ok(Translation {
        kernels,
        optimized,
        exits: out.exits,
        operations: out.operations,
        continuations: out.returns.points,
        eliminated,
        unresolved: (out.optimized && !out.waiting.is_empty()).then(|| out.waiting.into()),
    })
}
