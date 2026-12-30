//! 调用点已经解析并完成类初始化。只替换精确匹配的标准库签名。
use super::*;
use crate::native::native_system;

impl Output<'_> {
    pub(super) fn count_intrinsic(&self, f: &mut Function, target: MethodIndex, ok: Option<Value>) {
        if self.classes.intrinsic_stats {
            let addr = f.iconst(
                I64,
                crate::jit::intrinsics::count as *const () as usize as i64,
            );
            let class = f.iconst(I32, target.class_id.into());
            let method = f.iconst(I32, target.method_id.into());
            let ok = ok.unwrap_or_else(|| f.iconst(I32, 1));
            f.indirect(addr, &[self.table, class, method, ok], &[]);
        }
    }
}

pub(super) fn static_call(
    f: &mut Function,
    out: &mut Output,
    r: &mut Registers,
    pc: usize,
    target: MethodIndex,
) -> Option<()> {
    let class = &out.classes[target.class_id as usize];
    let method = &class.method_info[target.method_id as usize];
    let name = method.method_name.as_str();
    let desc = method.descriptor.as_str();
    let start = r.stack.len().checked_sub(method.param.len())?;
    let args = &r.stack[start..];
    let value = match class.class_name.as_str() {
        "java/lang/System" if args.is_empty() && desc == "()J" => {
            let addr = match name {
                "nanoTime" => native_system::nanos as *const (),
                "currentTimeMillis" => native_system::millis as *const (),
                _ => return None,
            };
            Reg(Long, abi::helper(f, addr as usize, &[], I64))
        }
        "java/lang/Math" | "java/lang/StrictMath" => match (name, desc, args) {
            ("abs", "(I)I", [Reg(Int, v)]) => Reg(Int, f.iabs(*v)),
            ("abs", "(J)J", [Reg(Long, v)]) => Reg(Long, f.iabs(*v)),
            ("min", "(II)I", [Reg(Int, a), Reg(Int, b)]) => Reg(Int, f.smin(*a, *b)),
            ("max", "(II)I", [Reg(Int, a), Reg(Int, b)]) => Reg(Int, f.smax(*a, *b)),
            ("min", "(JJ)J", [Reg(Long, a), Reg(Long, b)]) => Reg(Long, f.smin(*a, *b)),
            ("max", "(JJ)J", [Reg(Long, a), Reg(Long, b)]) => Reg(Long, f.smax(*a, *b)),
            (_, "(D)D", [Reg(Double, v)]) => {
                let op = match name {
                    "sqrt" => Op::Sqrt,
                    "floor" => Op::Floor,
                    "ceil" => Op::Ceil,
                    "rint" => Op::Rint,
                    _ => return None,
                };
                Reg(Double, f.result(op, &[*v], F64))
            }
            _ => return None,
        },
        "java/lang/Integer" | "java/lang/Long" => {
            let k = if class.class_name == "java/lang/Integer" {
                Int
            } else {
                Long
            };
            let &Reg(kind, v) = args.first()?;
            if kind != k {
                return None;
            }
            let ty = k.ty();
            match (name, desc, args) {
                (
                    "numberOfLeadingZeros" | "numberOfTrailingZeros" | "bitCount",
                    "(I)I" | "(J)I",
                    [_],
                ) => {
                    let value = if name == "bitCount" {
                        f.result(Op::BitCount, &[v], I32)
                    } else {
                        let n = if name == "numberOfTrailingZeros" {
                            f.result(Op::ReverseBits, &[v], ty)
                        } else {
                            v
                        };
                        let count = f.result(Op::Clz, &[n], ty);
                        if k == Long {
                            f.ireduce(I32, count)
                        } else {
                            count
                        }
                    };
                    Reg(Int, value)
                }
                ("reverse", "(I)I" | "(J)J", [_]) => Reg(k, f.result(Op::ReverseBits, &[v], ty)),
                ("reverseBytes", "(I)I" | "(J)J", [_]) => {
                    Reg(k, f.result(Op::ReverseBytes, &[v], ty))
                }
                ("rotateLeft" | "rotateRight", "(II)I" | "(JI)J", [_, Reg(Int, distance)]) => {
                    let shift = if name == "rotateLeft" {
                        f.ineg(*distance)
                    } else {
                        *distance
                    };
                    Reg(k, f.result(Op::RotateRight, &[v, shift], ty))
                }
                _ => return None,
            }
        }
        "java/util/Arrays" => return arrays(f, out, r, pc, target, name, desc),
        _ => return None,
    };
    out.count_intrinsic(f, target, None);
    r.stack.truncate(start);
    r.stack.push(value);
    Some(())
}

// 只处理一维基本类型数组。写入之前由运行时核对类型、区间和长度。
fn arrays(
    f: &mut Function,
    out: &mut Output,
    r: &mut Registers,
    pc: usize,
    target: MethodIndex,
    name: &str,
    desc: &str,
) -> Option<()> {
    let (atype, k) = match desc.as_bytes().get(2)? {
        b'Z' => (4, Int),
        b'C' => (5, Int),
        b'F' => (6, Float),
        b'D' => (7, Double),
        b'B' => (8, Int),
        b'S' => (9, Int),
        b'I' => (10, Int),
        b'J' => (11, Long),
        _ => return None,
    };
    let elem = desc.as_bytes()[2];
    let tag = f.iconst(I32, atype);
    let n = r.stack.len();
    match (name, desc.as_bytes(), r.stack.as_slice()) {
        ("equals", [b'(', b'[', _, b'[', b, b')', b'Z'], [.., Reg(Ref, a), Reg(Ref, b_id)])
            if *b == elem =>
        {
            let result = abi::helper(
                f,
                crate::jit::intrinsics::array_equals as *const () as usize,
                &[(I64, out.heap), (I32, *a), (I32, *b_id), (I32, tag)],
                I32,
            );
            let ok = f.icmp_imm(IntCC::SignedGreaterThanOrEqual, result, 0);
            out.count_intrinsic(f, target, Some(ok));
            out.guard(f, ok, r, pc);
            r.stack.truncate(n - 2);
            r.stack.push(Reg(Int, result));
        }
        ("fill", [b'(', b'[', _, b, b')', b'V'], [.., Reg(Ref, a), Reg(kind, v)])
            if *b == elem && *kind == k =>
        {
            let bits = match k {
                Float => {
                    let x = f.bitcast(I32, *v);
                    f.uextend(I64, x)
                }
                Double => f.bitcast(I64, *v),
                Long => *v,
                _ => f.uextend(I64, *v),
            };
            let ok = abi::helper(
                f,
                crate::jit::intrinsics::array_fill as *const () as usize,
                &[(I64, out.heap), (I32, *a), (I64, bits), (I32, tag)],
                I32,
            );
            out.count_intrinsic(f, target, Some(ok));
            out.guard(f, ok, r, pc);
            r.stack.truncate(n - 2);
        }
        _ => return None,
    };
    Some(())
}

// 数组没有普通接收者的类编号。只有 final 的 getClass 和数组自己的 clone
// 可以在查询多态分派记录之前用已解析的声明。
pub(super) fn object_call(
    f: &mut Function,
    out: &mut Output,
    r: &mut Registers,
    caller: &Class,
    ins: &Instruction,
    layout: &ParameterLayout,
) -> Option<()> {
    let target = layout.declared?;
    let owner = out.classes.get(target.class_id as usize)?;
    if owner.loader != Loader::Bootstrap || owner.class_name != "java/lang/Object" {
        return None;
    }
    let method = owner.method_info.get(target.method_id as usize)?;
    if !MethodAccessFlag::Native.is_set(method.access_flag)
        || MethodAccessFlag::Synchronized.is_set(method.access_flag)
        || MethodAccessFlag::Static.is_set(method.access_flag)
    {
        return None;
    }
    let Cp::Methodref(index, _) = caller.constant_pool.get(ins.arg as usize)? else {
        return None;
    };
    let desc = caller.class_name_at(*index)?;
    let Reg(Ref, id) = *r.stack.last()? else {
        return None;
    };
    match (method.method_name.as_str(), method.descriptor.as_str()) {
        ("getClass", "()Ljava/lang/Class;")
            if MethodAccessFlag::Final.is_set(method.access_flag) && desc == "java/lang/Object" =>
        {
            let mirror = abi::helper(
                f,
                crate::jit::intrinsics::get_class as *const () as usize,
                &[(I64, out.heap), (I64, out.table), (I32, id)],
                I32,
            );
            let ok = f.icmp_imm(IntCC::NotEqual, mirror, 0);
            out.count_intrinsic(f, target, Some(ok));
            out.guard(f, ok, r, ins.pc);
            *r.stack.last_mut()? = Reg(Ref, mirror);
        }
        ("clone", "()Ljava/lang/Object;") if desc.starts_with('[') => {
            out.access(
                f,
                r,
                ins.pc,
                Operation::Descriptor(TypeCheck::new(desc.as_str(), caller.loader)),
                id,
            );
            out.clone_object(f, r, ins.pc, target, id, true);
        }
        _ => return None,
    }
    Some(())
}

impl Output<'_> {
    pub(super) fn clone_object(
        &mut self,
        f: &mut Function,
        r: &mut Registers,
        pc: usize,
        target: MethodIndex,
        id: Value,
        array: bool,
    ) {
        self.scalars.forget(f);
        let flag = f.iconst(I32, i64::from(array));
        let copy = abi::helper(
            f,
            crate::jit::intrinsics::clone_object as *const () as usize,
            &[(I64, self.heap), (I64, self.table), (I32, id), (I32, flag)],
            I32,
        );
        let ok = f.icmp_imm(IntCC::NotEqual, copy, 0);
        self.count_intrinsic(f, target, Some(ok));
        self.guard(f, ok, r, pc);
        *r.stack.last_mut().unwrap() = Reg(Ref, copy);
    }
}

// inline_java 已经按分派结果检查接收者，重写的 equals 不会走到这里。
pub(super) fn instance_call(
    f: &mut Function,
    out: &mut Output,
    r: &Registers,
    args: &Registers,
    pc: usize,
    target: MethodIndex,
    join: Block,
) -> Option<()> {
    use crate::runtime::heap::OBJECT_HEADER_SIZE;
    let class = &out.classes[target.class_id as usize];
    let method = &class.method_info[target.method_id as usize];
    let id = args.get(0, Ref)?;
    if out.optimized && class.class_name == "java/util/HashMap" {
        let put = match (method.method_name.as_str(), method.descriptor.as_str()) {
            ("resize", "()[Ljava/util/HashMap$Node;") => {
                hashmap::resize(f, out, args, target, join)?;
                return None;
            }
            ("getNode", "(ILjava/lang/Object;)Ljava/util/HashMap$Node;") => false,
            ("putVal", "(ILjava/lang/Object;Ljava/lang/Object;ZZ)Ljava/lang/Object;") => true,
            _ => return None,
        };
        hashmap::access(f, out, args, target, join, put)?;
        // 不确定时从 getNode / putVal 进入原方法，不重放 hashCode。
        return None;
    }
    // 基础层保留原调用的类型反馈。扩容直接进入原有调用路径，避免中断整个循环。
    if out.optimized
        && class.class_name == "java/lang/StringBuilder"
        && method.method_name == "append"
    {
        let ok = append(f, out, args, target)?;
        out.count_intrinsic(f, target, Some(ok));
        let grow = f.create_block();
        f.brif(ok, join, &[r.fuel, id], grow, &[]);
        f.switch_to_block(grow);
        return None;
    }
    let value = match (
        class.class_name.as_str(),
        method.method_name.as_str(),
        method.descriptor.as_str(),
    ) {
        ("java/lang/Object", "equals", "(Ljava/lang/Object;)Z") => {
            f.icmp(IntCC::Equal, id, args.get(1, Ref)?)
        }
        ("java/lang/String", "equals", "(Ljava/lang/Object;)Z")
        | ("java/lang/String", "compareTo", "(Ljava/lang/String;)I") => {
            let value = concat::offset(class, "value", "[C")?;
            let b = args.get(1, Ref)?;
            if out.optimized && method.method_name == "equals" {
                let yes = f.create_block();
                let no = f.create_block();
                let slow = f.create_block();
                let compare = f.create_block();
                let same = f.icmp(IntCC::Equal, id, b);
                let branch = f.brif(same, yes, &[], compare, &[]);
                if out.optimize_loop {
                    out.loops.strings.insert(branch, [id, b]);
                }
                f.switch_to_block(compare);
                short_string_equals(f, out, id, b, yes, no, slow);
                for (block, answer) in [(yes, 1), (no, 0)] {
                    f.switch_to_block(block);
                    out.count_intrinsic(f, target, None);
                    let result = f.iconst(I32, answer);
                    f.jump(join, &[r.fuel, result]);
                }
                f.switch_to_block(slow);
                f.set_cold_block(slow);
            }
            let field = f.iconst(I32, value.into());
            let equals = f.iconst(I32, i64::from(method.method_name == "equals"));
            let result = abi::helper(
                f,
                crate::jit::intrinsics::string_compare as *const () as usize,
                &[
                    (I64, out.heap),
                    (I32, id),
                    (I32, b),
                    (I32, field),
                    (I32, equals),
                ],
                I64,
            );
            let ok = f.icmp_imm(IntCC::NotEqual, result, i64::MAX);
            out.count_intrinsic(f, target, Some(ok));
            out.guard(f, ok, r, pc);
            let answer = f.ireduce(I32, result);
            f.jump(join, &[r.fuel, answer]);
            return Some(());
        }
        ("java/lang/String", "hashCode", "()I") => {
            let hash = heap::plain_offset(class, "hash", "I")?;
            let chars = concat::offset(class, "value", "[C")?;
            let start = tlab::decode(f, id);
            let base = out.address(f, start);
            let cached = f.load(I32, Memory::Java, base, (OBJECT_HEADER_SIZE + hash) as i32);
            let miss = f.create_block();
            if out.classes.intrinsic_stats {
                let hit = f.create_block();
                f.brif(cached, hit, &[], miss, &[]);
                f.switch_to_block(hit);
                out.count_intrinsic(f, target, None);
                f.jump(join, &[r.fuel, cached]);
            } else {
                f.brif(cached, join, &[r.fuel, cached], miss, &[]);
            }
            f.switch_to_block(miss);
            out.scalars.forget(f);
            let chars = f.iconst(I32, chars.into());
            let hash = f.iconst(I32, hash.into());
            let result = abi::helper(
                f,
                crate::jit::intrinsics::string_hash as *const () as usize,
                &[(I64, out.heap), (I32, id), (I32, chars), (I32, hash)],
                I64,
            );
            let valid = f.icmp_imm(IntCC::SignedGreaterThanOrEqual, result, 0);
            out.count_intrinsic(f, target, Some(valid));
            out.guard(f, valid, r, pc);
            let value = f.ireduce(I32, result);
            f.jump(join, &[r.fuel, value]);
            return Some(());
        }
        ("java/lang/String", "length", "()I")
        | ("java/lang/String", "isEmpty", "()Z")
        | ("java/lang/String", "charAt", "(I)C") => {
            let field = concat::offset(class, "value", "[C")?;
            let start = tlab::decode(f, id);
            let base = out.address(f, start);
            let array = heap::load(f, base, (OBJECT_HEADER_SIZE + field) as i32, I32);
            let fail = f.create_block();
            let ptr = out.pointer(f, array, fail);
            let tag = f.load(I32, Memory::ReadOnly, ptr, 0);
            let chars = f.icmp_imm(IntCC::Equal, tag, 5);
            out.checked(f, chars, fail, r, pc);
            let len = f.load(I32, Memory::ReadOnly, ptr, 4);
            match method.method_name.as_str() {
                "length" => len,
                "isEmpty" => f.icmp_imm(IntCC::Equal, len, 0),
                _ => {
                    let index = args.get(1, Int)?;
                    let valid = f.icmp(IntCC::UnsignedLessThan, index, len);
                    out.count_intrinsic(f, target, Some(valid));
                    out.guard(f, valid, r, pc);
                    let wide = f.uextend(I64, index);
                    let bytes = f.ishl_imm(wide, 1);
                    let pos = f.iadd(ptr, bytes);
                    let code =
                        heap::load(f, pos, crate::runtime::heap::ARRAY_HEADER_SIZE as i32, I16);
                    let answer = f.uextend(I32, code);
                    f.jump(join, &[r.fuel, answer]);
                    return Some(());
                }
            }
        }
        _ => return None,
    };
    out.count_intrinsic(f, target, None);
    f.jump(join, &[r.fuel, value]);
    Some(())
}

// 对短字符串按堆中的 32 位槽比较，每个槽含两个 UTF-16 码元。
// 奇数长度忽略最后的填充位，长串走原实现，限制无安全点的循环长度。
pub(super) fn short_string_equals(
    f: &mut Function,
    out: &Output,
    a: Value,
    b: Value,
    yes: Block,
    no: Block,
    slow: Block,
) {
    use crate::runtime::heap::{CLASS_SHIFT, OBJECT_HEADER_SIZE};
    let Some((tag, offset)) = out
        .classes
        .iter()
        .find(|c| c.loader == Loader::Bootstrap && c.class_name == "java/lang/String")
        .and_then(|c| {
            Some((
                (c.id as i64) << CLASS_SHIFT,
                heap::plain_offset(c, "value", "[C")?,
            ))
        })
    else {
        f.jump(slow, &[]);
        return;
    };
    let chars = |f: &mut Function, id| {
        let ptr = out.pointer(f, id, slow);
        let actual = f.load(I32, Memory::ReadOnly, ptr, 0);
        let string = f.icmp_imm(IntCC::Equal, actual, tag);
        heap::check(f, string, slow);
        let array = f.load(I32, Memory::Java, ptr, (OBJECT_HEADER_SIZE + offset) as i32);
        let data = out.pointer(f, array, slow);
        let actual = f.load(I32, Memory::ReadOnly, data, 0);
        let valid = f.icmp_imm(IntCC::Equal, actual, 5);
        heap::check(f, valid, slow);
        (data, f.load(I32, Memory::ReadOnly, data, 4))
    };
    let (left, len) = chars(f, a);
    let (right, other) = chars(f, b);
    let same = f.icmp(IntCC::Equal, len, other);
    heap::check(f, same, no);
    let short = f.icmp_imm(IntCC::UnsignedLessThanOrEqual, len, 64);
    heap::check(f, short, slow);
    let even = f.band_imm(len, -2);
    let end = f.ishl_imm(even, 1);
    let pairs = f.create_block();
    let tail = f.create_block();
    let pos = f.append_block_param(pairs, I32);
    let zero = f.iconst(I32, 0);
    f.brif(end, pairs, &[zero], tail, &[]);
    let diff = |f: &mut Function, pos| {
        let index = f.uextend(I64, pos);
        let x = f.iadd(left, index);
        let y = f.iadd(right, index);
        let x = f.load(I32, Memory::Java, x, 8);
        let y = f.load(I32, Memory::Java, y, 8);
        f.bxor(x, y)
    };
    f.switch_to_block(pairs);
    let bits = diff(f, pos);
    let same = f.icmp_imm(IntCC::Equal, bits, 0);
    heap::check(f, same, no);
    let next = f.iadd_imm(pos, 4);
    let more = f.icmp(IntCC::UnsignedLessThan, next, end);
    f.brif(more, pairs, &[next], tail, &[]);
    f.switch_to_block(tail);
    let odd = f.band_imm(len, 1);
    heap::check(f, odd, yes);
    let bits = diff(f, end);
    let unit = f.band_imm(bits, 65535);
    f.brif(unit, no, &[], yes, &[]);
}

// 这里仅处理单个 append。new 到 toString 的整段拼接仍由 concat 优先处理。
fn append(
    f: &mut Function,
    out: &mut Output,
    args: &Registers,
    target: MethodIndex,
) -> Option<Value> {
    use crate::jit::concat::Part;
    let class = &out.classes[target.class_id as usize];
    let parent = out.classes.get(class.super_class_id)?;
    if parent.loader != Loader::Bootstrap || parent.class_name != "java/lang/AbstractStringBuilder"
    {
        return None;
    }
    let field = concat::offset(parent, "value", "[C")?;
    let length = concat::offset(parent, "count", "I")?;
    let desc = &class.method_info[target.method_id as usize].descriptor;
    let loaded = |name: &str| {
        out.classes
            .iter()
            .find(|c| c.loader == Loader::Bootstrap && c.class_name == name && c.init.initialized())
    };
    let (mode, arg, string_field) = match desc.as_str() {
        "(I)Ljava/lang/StringBuilder;" => {
            loaded("java/lang/Integer")?;
            (Part::Decimal, args.get(1, Int)?, 0)
        }
        "(C)Ljava/lang/StringBuilder;" => (Part::Unit, args.get(1, Int)?, 0),
        "(Ljava/lang/String;)Ljava/lang/StringBuilder;" => {
            let field = concat::offset(loaded("java/lang/String")?, "value", "[C")?;
            (Part::Text, args.get(1, Ref)?, field)
        }
        _ => return None,
    };
    let builder = args.get(0, Ref)?;
    out.scalars.forget(f);
    let value = f.iconst(I32, field.into());
    let count = f.iconst(I32, length.into());
    let mode = f.iconst(I32, mode as i64);
    let string = f.iconst(I32, string_field.into());
    Some(abi::helper(
        f,
        crate::jit::intrinsics::append as *const () as usize,
        &[
            (I64, out.heap),
            (I32, builder),
            (I32, arg),
            (I32, value),
            (I32, count),
            (I32, mode),
            (I32, string),
        ],
        I32,
    ))
}

pub(super) mod atomic;
pub(super) mod concat;
pub(super) mod hashmap;
