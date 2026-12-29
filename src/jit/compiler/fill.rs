//! 连续执行若干次 a[i] = new T(...)。构造器只允许把整数参数写入自身，
//! 因此预留空间后到数组发布之间没有 Java 调用、异常、同步或安全点。
use super::*;
use crate::runtime::heap::{instance_bytes, reference_array_tag, CLASS_SHIFT, OBJECT_HEADER_SIZE};

const BATCH: u32 = 8;

struct Fill<'a> {
    index: usize,
    array: &'a Instruction,
    limit: Option<Value>,
    args: &'a [Instruction],
    class: usize,
    fields: Vec<(usize, i32)>,
}

fn int_local(ins: &Instruction) -> Option<usize> {
    matches!(ins.op, 0x15 | 0x1a..=0x1d).then(|| local_slot(ins).1)
}

// 只接受已解析的直接构造器。父类必须是 Object，其构造器只执行 return。
fn fields(
    program: &Program,
    caller: &Class,
    class: &Class,
    call: &Instruction,
    argc: usize,
) -> Option<Vec<(usize, i32)>> {
    let classes = program.classes;
    let special = |owner: &Class, ins: &Instruction| {
        let layout = classes
            .cache(owner.id)
            .parameter_layouts
            .get(ins.arg as usize)?;
        let (InvocationKind::Special, receiver, target) = layout.last_call? else {
            return None;
        };
        let method = classes
            .get(target.class_id as usize)?
            .method_info
            .get(target.method_id as usize)?;
        (ins.op == 0xb7
            && receiver as usize == class.id
            && method.method_name == "<init>"
            && !MethodAccessFlag::Synchronized.is_set(method.access_flag)
            && !MethodAccessFlag::Static.is_set(method.access_flag))
        .then_some(method)
    };
    let init = special(caller, call)?;
    if init.class_id as usize != class.id
        || init.descriptor != format!("({})V", "I".repeat(argc))
        || init.code.len() > 48
        || class.has_finalizer
        || !class.wide_offsets.is_empty()
    {
        return None;
    }
    let (code, _) = decode(&init.code, 0, init.code.len())?;
    let [this, parent, writes @ .., ret] = &code[..] else {
        return None;
    };
    let base = special(class, parent)?;
    if this.op != 0x2a
        || !base.is_object_init()
        || base.code != [0xb1]
        || base.class_id as usize != class.super_class_id
        || classes.get(class.super_class_id)?.loader != Loader::Bootstrap
        || ret.op != 0xb1
        || !writes.len().is_multiple_of(3)
    {
        return None;
    }
    let mut stores = Vec::new();
    for [this, arg, put] in writes.as_chunks::<3>().0 {
        if this.op != 0x2a || put.op != 0xb5 {
            return None;
        }
        let param = int_local(arg)?.checked_sub(1)?;
        let (
            Field::Instance {
                owner,
                offset,
                ty: crate::common::param::DataType::Int,
                ..
            },
            Int,
            false,
        ) = Field::resolve(
            classes,
            class,
            put.arg as u16,
            put.op,
            true,
            &mut Vec::new(),
        )?
        else {
            return None;
        };
        if owner != class.id
            || param >= argc
            || !offset.is_multiple_of(4)
            || offset.checked_add(4)? > class.instance_size
        {
            return None;
        }
        stores.push((param, (OBJECT_HEADER_SIZE + offset) as i32));
    }
    Some(stores)
}

fn plan<'a>(
    program: &Program,
    caller: &Class,
    r: &Registers,
    code: &'a [Instruction],
) -> Option<Fill<'a>> {
    // javac 的两种循环上界：i < array.length 或 i < n。
    let [i, bound, rest @ ..] = code else {
        return None;
    };
    let (limit, body) = if let Some(slot) = int_local(bound) {
        (Some(r.get(slot, Int)?), rest)
    } else if rest.first()?.op == 0xbe {
        (None, &rest[1..])
    } else {
        return None;
    };
    let [test, array, sub, new, dup, tail @ ..] = body else {
        return None;
    };
    let index = int_local(i)?;
    if !r.stack.is_empty()
        || test.op != 0xa2
        || (limit.is_none() && (bound.op != array.op || bound.arg != array.arg))
        || !matches!(array.op, 0x19 | 0x2a..=0x2d | 0xb2)
        || int_local(sub)? != index
        || new.op != 0xbb
        || dup.op != 0x59
    {
        return None;
    }
    let n = tail.iter().take(17).position(|ins| ins.op == 0xb7)?;
    let [call, store, inc, back, ..] = &tail[n..] else {
        return None;
    };
    if store.op != 0x53
        || inc.op != 0x84
        || (inc.arg as u32 >> 16) as usize != index
        || inc.arg as i16 != 1
        || !matches!(back.op, 0xa7 | 0xc8)
        || back.dest != Some(i.pc)
    {
        return None;
    }
    let args = &tail[..n];
    let mut argc = 0usize;
    for ins in args {
        match ins.op {
            0x02..=0x08 | 0x10 | 0x11 => argc += 1,
            0x15 | 0x1a..=0x1d => {
                r.get(int_local(ins)?, Int)?;
                argc += 1;
            }
            0x60 | 0x64 | 0x68 | 0x78 | 0x7a | 0x7c | 0x7e | 0x80 | 0x82 if argc >= 2 => argc -= 1,
            _ => return None,
        }
    }
    let Operation::Object(class) = program.allocation(caller, new, &mut Vec::new())? else {
        return None;
    };
    let layout = program.classes.get(class)?;
    if instance_bytes(layout) > 64 {
        return None;
    }
    let fields = fields(program, caller, layout, call, argc)?;
    Some(Fill {
        index,
        array,
        limit,
        args,
        class,
        fields,
    })
}

// 所有对象头写完才设置起始位。最多跨两个位图字，共享字仍用原子 OR。
fn publish(f: &mut Function, out: &Output, id: Value, stride: u32) {
    let bits = (0..BATCH).fold(0i64, |mask, n| mask | (1 << (n * stride)));
    let step = f.iconst(I32, i64::from(stride));
    tlab::register(f, out, id, step, BATCH);
    let ptr = tlab::start_word(f, out, id);
    let mask = f.iconst(I64, bits);
    let lo = f.ishl(mask, id);
    f.atomic_or(ptr, lo);
    let bit = f.band_imm(id, 63);
    let cross = f.icmp_imm(
        IntCC::UnsignedGreaterThan,
        bit,
        i64::from(63 - (BATCH - 1) * stride),
    );
    let second = f.create_block();
    let done = f.create_block();
    f.brif(cross, second, &[], done, &[]);
    f.switch_to_block(second);
    let shift = f.ineg(bit);
    let hi = f.ushr(mask, shift);
    let next = f.iadd_imm(ptr, 8);
    f.atomic_or(next, hi);
    f.jump(done, &[]);
    f.switch_to_block(done);
}

pub(super) fn emit(
    f: &mut Function,
    out: &mut Output,
    program: &Program,
    caller: &Class,
    r: &Registers,
    code: &[Instruction],
    live: liveness::Live,
) -> Option<()> {
    let Some(p) = plan(program, caller, r, code) else {
        return Some(());
    };
    let id = if p.array.op == 0xb2 {
        let Some((Field::Static { field, .. }, Ref, false)) = Field::resolve(
            program.classes,
            caller,
            p.array.arg as u16,
            0xb2,
            false,
            &mut Vec::new(),
        ) else {
            return Some(());
        };
        let raw = out.static_field(f, field, true);
        f.ireduce(I32, raw)
    } else {
        r.get(local_slot(p.array).1, Ref)?
    };
    let slow = f.create_block();
    let fuel = f.icmp_imm(IntCC::UnsignedGreaterThan, r.fuel, i64::from(BATCH));
    heap::check(f, fuel, slow);
    let array = out.pointer(f, id, slow);
    let tag = f.load(I32, Memory::ReadOnly, array, 0);
    let exact = f.icmp_imm(
        IntCC::Equal,
        tag,
        i64::from(reference_array_tag(p.class as u32)),
    );
    heap::check(f, exact, slow);
    let len = f.load(I32, Memory::ReadOnly, array, 4);
    let len = f.uextend(I64, len);
    let first = r.get(p.index, Int)?;
    let start = f.uextend(I64, first);
    let end = f.iadd_imm(start, i64::from(BATCH));
    let fits = f.icmp(IntCC::UnsignedLessThanOrEqual, end, len);
    heap::check(f, fits, slow);
    if let Some(limit) = p.limit {
        let limit = f.sextend(I64, limit);
        let within = f.icmp(IntCC::SignedLessThanOrEqual, end, limit);
        heap::check(f, within, slow);
    }
    // 预留后没有安全点，全部新引用在下一次轮询前都已写入 Java 数组。
    let size = instance_bytes(&out.classes[p.class]);
    let bytes = f.iconst(I64, i64::from(BATCH * size));
    let pos = tlab::reserve(f, out, bytes, slow);
    let base = out.tlab_address(f, pos);
    let tag = f.iconst(I32, (p.class << CLASS_SHIFT) as i64);
    let mut next = r.clone();
    for n in 0..BATCH {
        let offset = (n * size) as i32;
        f.store(tag, base, offset);
        let i = f.iadd_imm(first, i64::from(n));
        next.set(p.index, Reg(Int, i))?;
        for arg in p.args {
            match arg.op {
                0x02..=0x08 | 0x10 | 0x11 => next.stack.push(constant(f, arg, caller, program)?),
                0x15 | 0x1a..=0x1d => local(&mut next, arg)?,
                _ => math(f, &mut next, arg, out)?,
            }
        }
        for &(arg, field) in &p.fields {
            f.store(next.stack[arg].1, base, offset + field);
        }
        next.stack.clear();
    }
    let object = tlab::encode(f, pos);
    publish(f, out, object, size / 8);
    f.fence();
    let delta = f.ishl_imm(start, 2);
    let ptr = f.iadd(array, delta);
    let ptr = f.iadd_imm(ptr, i64::from(crate::runtime::heap::ARRAY_HEADER_SIZE));
    out.store_refs(
        f,
        heap::ArraySlot {
            ptr,
            array: id,
            index: first,
        },
        object,
        size / 8,
        BATCH,
    );
    next.fuel = f.iadd_imm(r.fuel, -i64::from(BATCH));
    next.set(p.index, Reg(Int, f.ireduce(I32, end)))?;
    let (head, args) = out.edge(f, code[0].pc, &next, live)?;
    f.jump(head, &args);
    f.switch_to_block(slow);
    Some(())
}
