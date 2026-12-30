use super::*;
pub(super) fn integer_extreme(
    f: &mut Function,
    args: &Registers,
    desc: &str,
    code: &[u8],
) -> Option<Value> {
    let (a, b, max) = match (desc, code) {
        // iload_0, iload_1, if_icmplt/gt, iload_0, goto, iload_1, ireturn
        ("(II)I", [0x1a, 0x1b, op @ (0xa1 | 0xa3), 0, 7, 0x1a, 0xa7, 0, 4, 0x1b, 0xac]) => {
            (args.get(0, Int)?, args.get(1, Int)?, *op == 0xa1)
        }
        // lload_0, lload_2, lcmp, iflt/gt, lload_0, goto, lload_2, lreturn
        ("(JJ)J", [0x1e, 0x20, 0x94, op @ (0x9b | 0x9d), 0, 7, 0x1e, 0xa7, 0, 4, 0x20, 0xad]) => {
            (args.get(0, Long)?, args.get(2, Long)?, *op == 0x9b)
        }
        _ => return None,
    };
    Some(if max { f.smax(a, b) } else { f.smin(a, b) })
}

pub(super) fn inline_java(
    f: &mut Function,
    r: &Registers,
    out: &mut Output,
    program: &Program,
    args: &Registers,
    ins: &Instruction,
    call: InlineCall,
) -> Option<Inline> {
    let InlineCall {
        limit,
        receiver,
        target,
        alternate,
        join,
    } = call;
    let (pc, op) = (ins.pc, ins.op);
    let class = program.classes.get(target.class_id as usize)?;
    let method = class.method_info.get(target.method_id as usize)?;
    // 分别判断每个内联分支的实际类型，需要登记的对象在 invokespecial 处恢复。
    if method.is_object_init() && program.classes.get(receiver? as usize)?.has_finalizer {
        return Some(Inline::Unavailable);
    }
    let synchronized = MethodAccessFlag::Synchronized.is_set(method.access_flag);
    let repeated = out.recursive.is_none() && out.parents.iter().any(|p| p.target == target);
    if (synchronized && receiver.is_none())
        || MethodAccessFlag::Static.is_set(method.access_flag) != receiver.is_none()
        || (!program.tiered && repeated)
    {
        return Some(Inline::Unavailable);
    }
    let Some(code) = method.attributes.iter().find_map(|attr| match attr {
        AttributeInfo::Code(c) => Some(c),
        _ => None,
    }) else {
        return Some(Inline::Unavailable);
    };
    let bytes = &code.body.code;
    // 内联到上限时，和大方法一样尝试调用独立的机器码入口。
    // 同步方法保留独立入口，回退时才能把持有的监视器交给对应的 Java 帧。
    let mut link = synchronized
        || out.parents.len() >= crate::jit::MAX_INLINE_DEPTH
        || bytes.len() > limit
        || repeated
        || (program.tiered
            && !out.optimize_loop
            && class.class_name == "java/lang/String"
            && !method.method_name.starts_with('<'))
        || bytes.len() > out.remaining
        || (program.compact
            && bytes.len() > 8
            && limit != COLD_CALL_LIMIT
            && !method.method_name.starts_with('<'));
    let ret = method.descriptor.rsplit_once(')')?.1;
    if bytes.len() > method_limit(program.tiered)
        || (link
            && !program.tiered
            && (limit == COLD_CALL_LIMIT || method.method_name.starts_with('<')))
    {
        return Some(Inline::Unavailable);
    }
    if !link {
        let Some((body, _)) = program.decode_body(bytes, 0, bytes.len(), false) else {
            return Some(Inline::Unavailable);
        };
        // 调用者只能优化一条循环路径。较大的静态循环单独编译，保留自己的优化机会。
        // 短包装方法仍然展开，避免多一层调用。
        link = program.optimized
            && program.tiered
            && out.optimize_loop
            && op == 0xb8
            && limit <= 192
            && bytes.len() > 32
            && body.iter().any(backward);
    }
    let is_instance = usize::from(receiver.is_some());
    let start = r
        .stack
        .len()
        .checked_sub(method.param.len() + is_instance)?;
    let occupied: usize = out
        .parents
        .iter()
        .map(|p| p.regs.locals.len() + p.regs.stack.len())
        .sum();
    if occupied + r.locals.len() + start + code.max_locals as usize + code.max_stack as usize
        > SLOTS
    {
        return Some(Inline::Unavailable);
    }
    if args.locals.len() > code.max_locals as usize {
        return None;
    }
    if program.optimized
        && receiver.is_none()
        && code.exception_table.is_empty()
        && code.max_stack as usize >= args.locals.len()
    {
        if let Some(value) = integer_extreme(f, args, &method.descriptor, bytes) {
            f.jump(join, &[r.fuel, value]);
            return Some(Inline::Continue);
        }
    }
    let checked = receiver.map(|class| out.receiver(f, r, pc, args.locals[0].1, class, alternate));
    if !synchronized
        && class.loader == Loader::Bootstrap
        && checked.is_some()
        && intrinsics::instance_call(f, out, r, args, pc, target, join).is_some()
    {
        return Some(Inline::Continue);
    }
    if out.optimized
        && !synchronized
        && op == 0xb6
        && receiver == Some(class.id as u32)
        && class.loader == Loader::Bootstrap
        && class.class_name == "java/lang/String"
        && method.method_name == "concat"
        && method.descriptor == "(Ljava/lang/String;)Ljava/lang/String;"
    {
        concat::string_call(f, out, r, pc, class, args, join);
    }
    if link && out.recursive.is_some() {
        // 自递归有独立的深度和调用预算，不走跨方法分派。
        return Some(Inline::Unavailable);
    }
    if link {
        linked_call(f, out, r, pc, args, CallTarget::Fixed(target), (join, ret))?;
        return Some(Inline::Continue);
    }
    let mut child = args.clone();
    child
        .locals
        .resize(code.max_locals as usize, Reg(Empty, r.fuel));
    let mut parent = r.clone();
    parent.stack.truncate(start);
    out.parents.push(Parent {
        join,
        receiver: checked,
        regs: parent,
        pc,
        next: pc + if op == 0xb9 { 5 } else { 3 },
        target,
    });
    out.remaining -= bytes.len();
    let labels = std::mem::take(&mut out.labels);
    let callee = Body {
        method_id: target.method_id,
        handlers: &code.exception_table,
        class,
        code: bytes,
        max_stack: code.max_stack,
        start: 0,
        end: bytes.len(),
        osr: false,
        constructor: method.method_name == "<init>",
        join: Some((join, ret)),
    };
    // 内联方法的循环入口不一定经过，数组检查只在这个方法体内有效。
    let arrays = std::mem::take(&mut out.loop_arrays);
    let parent_loop = out.optimize_loop;
    let returns = emit_body(f, out, program, &callee, child)?;
    out.optimize_loop = parent_loop;
    out.loop_arrays = arrays;
    out.labels = labels;
    out.parents.pop();
    Some(if returns {
        Inline::Continue
    } else {
        Inline::Exited
    })
}

// 内联和直接递归都绕过了解释器的 ireturn，需要按 Java 返回类型收窄。
pub(super) fn narrow_return(f: &mut Function, value: Value, ty: u8) -> Value {
    match ty {
        b'B' | b'S' | b'C' => {
            let v = f.ireduce(if ty == b'B' { I8 } else { I16 }, value);
            if ty == b'C' {
                f.uextend(I32, v)
            } else {
                f.sextend(I32, v)
            }
        }
        b'Z' => f.band_imm(value, 1),
        _ => value,
    }
}

pub(super) fn inline_return(
    f: &mut Function,
    out: &mut Output,
    r: &Registers,
    ins: &Instruction,
    join: Block,
    ret: &str,
    loader: Loader,
) -> Option<()> {
    let mut args = vec![r.fuel];
    if ret == "V" {
        if ins.op != 0xb1 || !r.stack.is_empty() {
            return None;
        }
    } else {
        let k = Kind::descriptor(ret)?;
        let [Reg(actual, value)] = r.stack.as_slice() else {
            return None;
        };
        if *actual != k || TYPES.get((ins.op - 0xac) as usize)? != &k {
            return None;
        }
        if k == Ref {
            out.access(
                f,
                r,
                ins.pc,
                Operation::Descriptor(TypeCheck::new(ret, loader)),
                *value,
            );
        }
        let value = narrow_return(f, *value, ret.as_bytes()[0]);
        args.push(value);
    }
    f.jump(join, &args);
    Some(())
}
