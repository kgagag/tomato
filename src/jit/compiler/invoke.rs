use super::*;
pub(super) enum Inline {
    Unavailable,
    Continue,
    Exited,
}
pub(super) fn inline(
    f: &mut Function,
    r: &mut Registers,
    out: &mut Output,
    program: &Program,
    body: &Body,
    ins: &Instruction,
) -> Option<Inline> {
    let index = ins.arg as usize;
    let op = ins.op;
    let pc = ins.pc;
    let cached = program
        .classes
        .cache(body.class.id)
        .parameter_layouts
        .get(index);
    let candidate = if cached.is_none() && op == 0xb6 {
        local_virtual(body.class, index)
    } else {
        None
    };
    let Some(layout) = cached.or(candidate.as_ref()) else {
        out.waiting
            .push(Dependency::Call(body.class.id, index as u16));
        return Some(Inline::Unavailable);
    };
    if op == 0xb6 && intrinsics::object_call(f, out, r, body.class, ins, layout).is_some() {
        return Some(Inline::Continue);
    }
    let feedback = program
        .classes
        .cache(body.class.id)
        .profiles
        .get(&(body.method_id, pc));
    let mut second = None;
    let (mut receiver, target) = if out.recursive.is_some() {
        // 递归方法只能展开自身。子类重写由调用点的精确接收者检查退回解释器。
        let class_id = body.class.id as u32;
        (
            (op != 0xb8).then_some(class_id),
            MethodIndex {
                class_id,
                method_id: body.method_id,
            },
        )
    } else if op == 0xb8 {
        let Some(target) = layout.static_target else {
            out.waiting
                .push(Dependency::Call(body.class.id, index as u16));
            return Some(Inline::Unavailable);
        };
        (None, target)
    } else {
        let Some((kind, class, target)) = feedback.and_then(|p| p.target(0)).or(layout.last_call)
        else {
            out.waiting
                .push(Dependency::Call(body.class.id, index as u16));
            return Some(Inline::Unavailable);
        };
        if !matches!(
            (op, kind),
            (0xb6, InvocationKind::Virtual)
                | (0xb7, InvocationKind::Special)
                | (0xb9, InvocationKind::Interface)
        ) {
            return Some(Inline::Unavailable);
        }
        if op == 0xb9 && body.code[pc + 3] as usize != layout.slots + 1 {
            return None;
        }
        if let Some((other_kind, other, method)) =
            feedback.map_or(layout.previous_call, |p| p.target(1))
        {
            if other_kind == kind && other != class {
                second = Some((other, method));
            }
        }
        (Some(class), target)
    };
    let class = program.classes.get(target.class_id as usize)?;
    let method = class.method_info.get(target.method_id as usize)?;
    if op == 0xb8 && !class.init.initialized() {
        out.waiting.push(Dependency::Initialization(class.id));
        return Some(Inline::Unavailable);
    }
    if method.method_name.starts_with('<') && !(op == 0xb7 && method.method_name == "<init>") {
        return Some(Inline::Unavailable);
    }
    // super(...) 的目标固定。外层已验证 this 属于当前类时，沿用它的实际类型。
    if body.constructor
        && method.method_name == "<init>"
        && body.class.super_class_id == class.id
        && !body.class.super_class_name.is_empty()
        && body.class.lambda_host.is_none()
    {
        let start = r.stack.len().checked_sub(layout.parameters.len() + 1)?;
        if let Some(this) = out.known_receiver(r.stack[start].1) {
            if out.inherits(this.class, body.class.id) {
                receiver = Some(this.class);
                second = None;
            }
        }
    }
    // Object 的空构造器不依赖子类实现。多个子类共用 super() 时，
    // 仍按本次实际类型判断是否需要解释器登记 Finalizer。
    if op == 0xb7
        && body.constructor
        && body.class.super_class_id == class.id
        && method.is_object_init()
        && class.loader == Loader::Bootstrap
        && method.descriptor == "()V"
        && layout.parameters.is_empty()
        && !MethodAccessFlag::Synchronized.is_set(method.access_flag)
        && method
            .attributes
            .iter()
            .any(|a| matches!(a, AttributeInfo::Code(c) if c.body.code.as_ref() == [0xb1]))
    {
        let Reg(Ref, id) = *r.stack.last()? else {
            return None;
        };
        if out.known_receiver(id).is_none() {
            out.access(f, r, pc, Operation::EmptyConstructor(body.class.id), id);
            r.stack.pop();
            return Some(Inline::Continue);
        }
    }
    // 两个短 Java 方法可以复用已有的双态内联路径。较大方法以及 native 仍动态分派。
    let small = |target: MethodIndex| {
        program
            .classes
            .get(target.class_id as usize)
            .and_then(|c| c.method_info.get(target.method_id as usize))
            .is_some_and(|m| {
                !MethodAccessFlag::Synchronized.is_set(m.access_flag)
                    && m.attributes
                        .iter()
                        .any(|a| matches!(a, AttributeInfo::Code(c) if c.body.code.len() <= 16))
            })
    };
    let polymorphic = program.tiered
        && !out.optimize_loop
        && receiver.is_some()
        && second.is_some_and(|(_, other)| {
            !(program.optimized && matches!(op, 0xb6 | 0xb9) && small(target) && small(other))
        });
    let intrinsic = class.loader == Loader::Bootstrap
        && !MethodAccessFlag::Synchronized.is_set(method.access_flag);
    if intrinsic
        && op == 0xb8
        && MethodAccessFlag::Static.is_set(method.access_flag)
        && layout.parameters.len() == method.param.len()
        && intrinsics::static_call(f, out, r, pc, target).is_some()
    {
        return Some(Inline::Continue);
    }
    if MethodAccessFlag::Native.is_set(method.access_flag) && !polymorphic {
        if !intrinsic {
            return Some(Inline::Unavailable);
        }
        if op == 0xb7
            && class.class_name == "java/lang/Object"
            && method.method_name == "clone"
            && method.descriptor == "()Ljava/lang/Object;"
            && !MethodAccessFlag::Static.is_set(method.access_flag)
        {
            let Reg(Ref, id) = *r.stack.last()? else {
                return None;
            };
            out.receiver(f, r, pc, id, receiver?, None);
            out.clone_object(f, r, pc, target, id, false);
            return Some(Inline::Continue);
        }
        // 反射数组操作可能首次解析类或申请 GC。失败时仍保留调用前的参数。
        match (
            op,
            method.class_name.as_str(),
            method.method_name.as_str(),
            method.descriptor.as_str(),
        ) {
            (0xb6, "java/lang/Class", "getComponentType", "()Ljava/lang/Class;") => {
                let Reg(Ref, mirror) = *r.stack.last()? else {
                    return None;
                };
                out.receiver(f, r, pc, mirror, receiver?, None);
                out.access(f, r, pc, Operation::ArrayComponent, mirror);
                *r.stack.last_mut()? = read(f, out.slots, 0, Ref);
                return Some(Inline::Continue);
            }
            (
                0xb8,
                "java/lang/reflect/Array",
                "newArray",
                "(Ljava/lang/Class;I)Ljava/lang/Object;",
            ) => {
                let &[Reg(Ref, mirror), Reg(Int, len)] = r.stack.last_chunk()? else {
                    return None;
                };
                let len = f.uextend(I64, len);
                f.store(len, out.slots, 0);
                out.access(f, r, pc, Operation::ReflectArray, mirror);
                r.stack.truncate(r.stack.len() - 2);
                r.stack.push(read(f, out.slots, 0, Ref));
                return Some(Inline::Continue);
            }
            _ => {}
        }
        let Some(call) = crate::native::native::leaf_native(method) else {
            return Some(Inline::Unavailable);
        };
        if MethodAccessFlag::Static.is_set(method.access_flag) != receiver.is_none()
            || MethodAccessFlag::Synchronized.is_set(method.access_flag)
            || layout.parameters.len() != method.param.len()
        {
            return None;
        }
        let start = r.stack.len().checked_sub(layout.parameters.len())?;
        for (reg, range) in r.stack[start..].iter().zip(&layout.parameters) {
            if reg.0 != Kind::descriptor(method.descriptor.get(range.clone())?)? {
                return None;
            }
        }
        use crate::native::native::LeafNative;
        match call {
            LeafNative::IsInstance | LeafNative::IsAssignableFrom => {
                let receiver_slot = start.checked_sub(1)?;
                let [Reg(Ref, this), Reg(Ref, arg)] = r.stack[receiver_slot..] else {
                    return None;
                };
                out.receiver(f, r, pc, this, receiver?, None);
                let instance = matches!(call, LeafNative::IsInstance);
                if !instance {
                    out.access(
                        f,
                        r,
                        pc,
                        Operation::Descriptor(TypeCheck::new(
                            "Ljava/lang/Class;",
                            Loader::Bootstrap,
                        )),
                        arg,
                    );
                }
                let value = f.uextend(I64, arg);
                f.store(value, out.slots, 0);
                out.access(f, r, pc, Operation::TypeQuery { instance }, this);
                r.stack.truncate(receiver_slot);
                r.stack.push(read(f, out.slots, 0, Int));
            }
            LeafNative::CurrentThread => {
                // 共享代码必须读取当前执行线程的对象。启动早期没有绑定时交给解释器。
                let thread = f.load(
                    I32,
                    Memory::Plain,
                    out.table,
                    std::mem::offset_of!(crate::jit::Runtime, thread_object) as i32,
                );
                let bound = f.icmp_imm(IntCC::NotEqual, thread, 0);
                out.guard(f, bound, r, pc);
                r.stack.push(Reg(Ref, thread));
            }
            LeafNative::IdentityHash => {
                let Reg(Ref, id) = *r.stack.last()? else {
                    return None;
                };
                // 与解释器共享按需创建、随对象搬迁的身份哈希。
                if let Some(class) = receiver {
                    out.receiver(f, r, pc, id, class, None);
                }
                let hash = abi::helper(
                    f,
                    crate::jit::intrinsics::identity_hash as *const () as usize,
                    &[(I64, out.heap), (I64, out.table), (I32, id)],
                    I32,
                );
                *r.stack.last_mut()? = Reg(Int, hash);
            }
            LeafNative::ReadReference | LeafNative::ReadInt | LeafNative::ReadLong => {
                let receiver_slot = start.checked_sub(1)?;
                let [Reg(Ref, this), Reg(Ref, object), Reg(Long, offset)] =
                    r.stack[receiver_slot..]
                else {
                    return None;
                };
                if out.optimize_loop {
                    out.guards.stable.insert(this);
                }
                out.receiver(f, r, pc, this, receiver?, None);
                let value = if matches!(call, LeafNative::ReadReference) {
                    Reg(Ref, out.read_reference(f, r, pc, object, offset))
                } else {
                    let kind = if matches!(call, LeafNative::ReadLong) {
                        Long
                    } else {
                        Int
                    };
                    out.read_integer(f, r, pc, object, offset, kind)
                };
                r.stack.truncate(receiver_slot);
                r.stack.push(value);
            }
            LeafNative::AtomicWrite => {
                let receiver_slot = start.checked_sub(1)?;
                let [Reg(Ref, this), Reg(Ref, object), Reg(Long, offset), values @ ..] =
                    &r.stack[receiver_slot..]
                else {
                    return None;
                };
                let op = atomic::Write::new(*object, *offset, values, &method.method_name)?;
                if out.optimize_loop {
                    out.guards.stable.insert(*this);
                }
                out.receiver(f, r, pc, *this, receiver?, None);
                let result = out.atomic_write(f, r, pc, op);
                r.stack.truncate(receiver_slot);
                if let Some(v) = result {
                    r.stack.push(Reg(Int, v));
                }
            }
            LeafNative::BitCast(_) => {
                let k = Kind::descriptor(method.descriptor.rsplit_once(')')?.1)?;
                let [reg] = &mut r.stack[start..] else {
                    return None;
                };
                *reg = Reg(k, f.bitcast(k.ty(), reg.1));
            }
            LeafNative::ArrayCopy => {
                let [Reg(Ref, src), Reg(Int, from), Reg(Ref, dst), Reg(Int, to), Reg(Int, len)] =
                    r.stack[start..]
                else {
                    return None;
                };
                out.scalars.forget(f);
                let ok = abi::helper(
                    f,
                    crate::jit::runtime::array_copy as *const () as usize,
                    &[
                        (I64, out.heap),
                        (I32, src),
                        (I32, from),
                        (I32, dst),
                        (I32, to),
                        (I32, len),
                    ],
                    I32,
                );
                out.count_intrinsic(f, target, Some(ok));
                out.guard(f, ok, r, pc);
                r.stack.truncate(start);
                return Some(Inline::Continue);
            }
        }
        out.count_intrinsic(f, target, None);
        return Some(Inline::Continue);
    }
    let is_instance = usize::from(receiver.is_some());
    let start = r
        .stack
        .len()
        .checked_sub(method.param.len() + is_instance)?;
    // 同一个调用点的所有实现共用参数布局，引用检查只生成一次。
    if is_instance + layout.slots > SLOTS || method.param.len() != layout.parameters.len() {
        return None;
    }
    let mut args = Registers {
        locals: vec![Reg(Empty, r.fuel); is_instance + layout.slots],
        stack: vec![],
        fuel: r.fuel,
    };
    if receiver.is_some() {
        let this = r.stack[start];
        if this.0 != Ref {
            return None;
        }
        args.set(0, this)?;
    }
    let mut slot = is_instance;
    for (&arg, range) in r.stack[start + is_instance..]
        .iter()
        .zip(&layout.parameters)
    {
        let desc = method.descriptor.get(range.clone())?;
        if Kind::descriptor(desc)? != arg.0 {
            return None;
        }
        if arg.0 == Ref && out.recursive.is_some() {
            out.check_recursive_ref(f, r, pc, arg.1, desc, class.loader)?;
        } else if arg.0 == Ref {
            out.access(
                f,
                r,
                pc,
                Operation::Descriptor(TypeCheck::new(desc, class.loader)),
                arg.1,
            );
        }
        args.set(slot, arg)?;
        slot += 1 + usize::from(arg.0.wide());
    }
    let ret = method.descriptor.rsplit_once(')')?.1;
    let join = f.create_block();
    let fuel = f.append_block_param(join, I32);
    let value = if ret == "V" {
        None
    } else {
        let k = Kind::descriptor(ret)?;
        Some(Reg(k, f.append_block_param(join, k.ty())))
    };
    if polymorphic {
        let kind = match op {
            0xb6 => InvocationKind::Virtual,
            0xb7 => InvocationKind::Special,
            0xb9 => InvocationKind::Interface,
            _ => return None,
        };
        let dynamic = CallTarget::Dispatch {
            caller: body.class.id,
            index,
            kind,
        };
        linked_call(f, out, r, pc, &args, dynamic, (join, ret))?;
        f.switch_to_block(join);
        r.stack.truncate(start);
        r.fuel = fuel;
        r.stack.extend(value);
        return Some(Inline::Continue);
    }
    // 两个已解析的接收者共享返回块。第一种类型不匹配时才检查第二种。
    let alternate = second.map(|_| f.create_block());
    // 冷分支可能只猜到了父类方法。第一次失配由解释器解析，以后查实际类型的分派缓存。
    let dispatch = (out.recursive.is_none()
        && matches!(op, 0xb6 | 0xb9)
        && !out.known_receiver(r.stack[start].1).is_some_and(|this| {
            receiver == Some(this.class) || second.is_some_and(|(id, _)| id == this.class)
        }))
    .then(|| f.create_block());
    // 只给入口附近的小包装方法放宽首选目标的限制，避免复制两份大方法。
    // 未执行过的虚调用只尝试短方法，避免为冷分支展开大量代码。
    let limit = if program.tiered && !out.optimize_loop && out.recursive.is_none() {
        // 限制继续展开的代码量。包装方法已有循环后，后续调用沿用基础层的小方法预算。
        if program.optimized && out.loops.backedges.is_empty() {
            96
        } else {
            32
        }
    } else if candidate.is_some() {
        COLD_CALL_LIMIT
    } else if out.parents.len() <= 1 && body.code.len() <= 64 {
        384
    } else {
        192
    };
    let first = InlineCall {
        limit,
        receiver,
        target,
        alternate: alternate.or(dispatch),
        join,
    };
    let mut returns = match inline_java(f, r, out, program, &args, ins, first)? {
        Inline::Unavailable => return Some(Inline::Unavailable),
        Inline::Continue => true,
        Inline::Exited => false,
    };
    if let (Some(block), Some((class, target))) = (alternate, second) {
        f.switch_to_block(block);
        let other = InlineCall {
            limit: 192,
            receiver: Some(class),
            target,
            alternate: dispatch,
            join,
        };
        match inline_java(f, r, out, program, &args, ins, other)? {
            Inline::Unavailable => {
                if let Some(block) = dispatch {
                    f.jump(block, &[]);
                } else {
                    out.spill(f, r, pc, ResumeKind::Unsupported)
                }
            }
            Inline::Continue => returns = true,
            Inline::Exited => {}
        }
    }
    if let Some(block) = dispatch {
        f.switch_to_block(block);
        if returns {
            let kind = if op == 0xb6 {
                InvocationKind::Virtual
            } else {
                InvocationKind::Interface
            };
            let dynamic = CallTarget::Dispatch {
                caller: body.class.id,
                index,
                kind,
            };
            linked_call(f, out, r, pc, &args, dynamic, (join, ret))?;
        } else {
            out.spill(f, r, pc, ResumeKind::Guard);
        }
    }
    if !returns {
        return Some(Inline::Exited);
    }
    f.switch_to_block(join);
    r.stack.truncate(start);
    r.fuel = fuel;
    // 所有能到达返回块的路径均已检查过返回类型。
    if let Some(Reg(Ref, id)) = value {
        out.known_types.insert(id, ret.into());
    }
    r.stack.extend(value);
    Some(Inline::Continue)
}

pub(super) fn linked_call(
    f: &mut Function,
    out: &mut Output,
    r: &Registers,
    pc: usize,
    child: &Registers,
    target: CallTarget,
    (join, ret): (Block, &str),
) -> Option<()> {
    // 独立的机器码入口也可能修改对象，快速调用不经过下面的运行时分派。
    out.scalars.forget(f);
    if out.optimized {
        if let CallTarget::Fixed(method) = target {
            out.typed_call(f, r, pc, child, method, join)?;
        }
    }
    // 引用参数的类型检查也会使用临时槽，必须全部通过后再写入参数。
    for (i, &reg) in child.locals.iter().enumerate() {
        if !matches!(reg.0, Empty | Tail) {
            let value = bits(f, reg);
            f.store(value, out.slots, (i * 8) as i32);
        }
    }
    let zero = f.iconst(I32, 0);
    let input = child.locals.iter().map(|v| v.0).collect();
    let result = if ret == "V" {
        None
    } else {
        Some(Kind::descriptor(ret)?)
    };
    out.access(f, r, pc, Operation::Call(target, input, result), zero);
    if let Some(kind) = result {
        let raw = read(f, out.slots, 0, kind);
        let value = narrow_return(f, raw.1, ret.as_bytes()[0]);
        f.jump(join, &[r.fuel, value]);
    } else {
        f.jump(join, &[r.fuel]);
    }
    Some(())
}
