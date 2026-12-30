//! 识别 javac 8 生成的 new StringBuilder().append(...) 直线片段。
//! 不跨跳转目标、任意方法调用、volatile 读或写指令。失败时从 new 恢复。
mod direct;
use super::*;
use crate::common::param::DataType;
use crate::jit::concat::{Part, Plan, MAX_PARTS};
use crate::jit::runtime::StaticField;
use std::collections::BTreeSet;

fn method<'a>(
    program: &'a Program,
    caller: &Class,
    builder: &Class,
    ins: &Instruction,
) -> Option<(&'a str, &'a str)> {
    let layout = program
        .classes
        .cache(caller.id)
        .parameter_layouts
        .get(ins.arg as usize)?;
    let (kind, receiver, target) = layout.last_call?;
    if receiver as usize != builder.id
        || target.class_id != receiver
        || !matches!(
            (ins.op, kind),
            (0xb7, InvocationKind::Special) | (0xb6, InvocationKind::Virtual)
        )
    {
        return None;
    }
    let m = program
        .classes
        .get(builder.id)?
        .method_info
        .get(target.method_id as usize)?;
    if MethodAccessFlag::Synchronized.is_set(m.access_flag)
        || MethodAccessFlag::Static.is_set(m.access_flag)
    {
        return None;
    }
    Some((&m.method_name, &m.descriptor))
}

enum Base {
    Register(Value),
    Static(StaticField),
}

struct Source {
    base: Base,
    fields: Vec<(u32, u32)>,
    kind: Kind,
}

struct Input {
    source: Source,
    index: Option<Source>,
    part: Part,
}

fn source(
    f: &mut Function,
    r: &Registers,
    program: &Program,
    body: &Body,
    code: &[Instruction],
) -> Option<(Source, usize)> {
    let first = code.first()?;
    let (base, mut k) = match first.op {
        0x01..=0x08 | 0x10..=0x13 => {
            let Reg(kind, value) = constant(f, first, body.class, program)?;
            (Base::Register(value), kind)
        }
        0x15 | 0x19 | 0x1a..=0x1d | 0x2a..=0x2d => {
            let (kind, slot) = local_slot(first);
            (Base::Register(r.get(slot, kind)?), kind)
        }
        // 仅接受已初始化类的 static final 引用。数组元素仍在执行时按下标读取。
        0xb2 => {
            let (
                Field::Static {
                    field,
                    immutable: true,
                },
                Ref,
                false,
            ) = Field::resolve(
                program.classes,
                body.class,
                first.arg as u16,
                first.op,
                body.constructor,
                &mut Vec::new(),
            )?
            else {
                return None;
            };
            (Base::Static(field), Ref)
        }
        _ => return None,
    };
    let mut fields = Vec::new();
    let mut i = 1;
    while code.get(i)?.op == 0xb4 {
        if k != Ref || fields.len() == 3 {
            return None;
        }
        let (field, kind, volatile) = Field::resolve(
            program.classes,
            body.class,
            code[i].arg as u16,
            0xb4,
            body.constructor,
            &mut Vec::new(),
        )?;
        let Field::Instance {
            owner,
            instance_size,
            offset,
            ty,
            referent: false,
            ..
        } = field
        else {
            return None;
        };
        if volatile
            || !matches!(
                ty,
                DataType::Int | DataType::Reference(_) | DataType::Array { .. }
            )
            || !offset.is_multiple_of(4)
            || offset.checked_add(4)? > instance_size
            || offset > i32::MAX as u32 - crate::runtime::heap::OBJECT_HEADER_SIZE
        {
            return None;
        }
        fields.push((owner as u32, offset));
        k = kind;
        i += 1;
    }
    Some((
        Source {
            base,
            fields,
            kind: k,
        },
        i,
    ))
}

fn input(
    f: &mut Function,
    r: &Registers,
    program: &Program,
    body: &Body,
    builder: &Class,
    code: &[Instruction],
    constructor: bool,
) -> Option<(Input, usize)> {
    let (mut src, mut i) = source(f, r, program, body, code)?;
    let mut index = None;
    if !constructor && src.kind == Ref && code.get(i)?.op != 0xb6 {
        let (subscript, count) = source(f, r, program, body, &code[i..])?;
        if subscript.kind != Int || code.get(i + count)?.op != 0x32 {
            return None;
        }
        index = Some(subscript);
        i += count + 1;
    }
    let call = code.get(i)?;
    let mut part = match (
        constructor,
        call.op,
        src.kind,
        method(program, body.class, builder, call)?,
    ) {
        (true, 0xb7, Int, ("<init>", "(I)V")) => Part::Capacity,
        (false, 0xb6, Ref, ("append", "(Ljava/lang/String;)Ljava/lang/StringBuilder;")) => {
            Part::Text
        }
        (false, 0xb6, Int, ("append", "(C)Ljava/lang/StringBuilder;")) => Part::Unit,
        (false, 0xb6, Int, ("append", "(I)Ljava/lang/StringBuilder;")) => Part::Decimal,
        _ => return None,
    };
    let first = &code[0];
    // 单个 UTF-16 码元的字面量等价于 append(char)，包括相同的扩容边界。
    if matches!(part, Part::Text) && i == 1 && matches!(first.op, 0x12 | 0x13) {
        let pool = &body.class.constant_pool;
        if let Cp::String(index) = pool.get(first.arg as usize)? {
            if let Cp::Utf8(s) = pool.get(*index as usize)? {
                let mut units = s.encode_utf16();
                if let (Some(ch), None) = (units.next(), units.next()) {
                    part = Part::Unit;
                    src.base = Base::Register(f.iconst(I32, i64::from(ch)));
                }
            }
        }
    }
    Some((
        Input {
            source: src,
            index,
            part,
        },
        i + 1,
    ))
}

pub(in crate::jit::compiler) fn offset(class: &Class, name: &str, desc: &str) -> Option<u32> {
    let field = class.field_info.get(name)?;
    (field.descriptor == desc
        && field.offset.is_multiple_of(4)
        && field.offset.checked_add(4)? <= class.instance_size)
        .then_some(field.offset)
}

// 只在附近出现清空构建器的代码时尝试复用；执行时仍检查实际类型、长度和容量。
pub(in crate::jit::compiler) fn after_reset(
    program: &Program,
    caller: &Class,
    code: &[Instruction],
) -> bool {
    code.windows(2).rev().any(|w| {
        if w[0].op != 0x03 || w[1].op != 0xb6 {
            return false;
        }
        let Some(builder) = receiver(program, caller, &w[1]) else {
            return false;
        };
        builder.class_name == "java/lang/StringBuilder"
            && method(program, caller, builder, &w[1]) == Some(("setLength", "(I)V"))
    })
}

fn receiver<'a>(program: &'a Program, caller: &Class, ins: &Instruction) -> Option<&'a Class> {
    let (_, id, _) = program
        .classes
        .cache(caller.id)
        .parameter_layouts
        .get(ins.arg as usize)?
        .last_call?;
    program.classes.get(id as usize)
}

// 已有构建器上的连续追加。只提前读取局部变量和常量，不能跨越字段读取或调用。
pub(in crate::jit::compiler) fn append_chain(
    f: &mut Function,
    out: &mut Output,
    program: &Program,
    body: &Body,
    r: &mut Registers,
    code: &[Instruction],
    labels: &BTreeSet<usize>,
) -> Option<usize> {
    let [.., Reg(Ref, id), Reg(kind, arg)] = r.stack[..] else {
        return None;
    };
    let caller = body.class;
    let builder = receiver(program, caller, &code[0])?;
    if builder.loader != Loader::Bootstrap || builder.class_name != "java/lang/StringBuilder" {
        return None;
    }
    let first = match (kind, method(program, caller, builder, &code[0])?) {
        (Ref, ("append", "(Ljava/lang/String;)Ljava/lang/StringBuilder;")) => Part::Text,
        (Int, ("append", "(I)Ljava/lang/StringBuilder;")) => Part::Decimal,
        (Int, ("append", "(C)Ljava/lang/StringBuilder;")) => Part::Unit,
        _ => return None,
    };
    let mut args = vec![arg];
    let mut inputs = vec![first];
    let mut end = 1;
    while inputs.len() < MAX_PARTS && end + 1 < code.len() {
        let pair = &code[end..end + 2];
        if pair[1].op != 0xb6
            || pair.iter().any(|ins| labels.contains(&ins.pc))
            || !matches!(pair[0].op, 0x01..=0x08 | 0x10..=0x13 | 0x15 | 0x19 | 0x1a..=0x1d | 0x2a..=0x2d)
        {
            break;
        }
        let Some((item, 2)) = input(f, r, program, body, builder, pair, false) else {
            break;
        };
        let Base::Register(v) = item.source.base else {
            return None;
        };
        inputs.push(item.part);
        args.push(v);
        end += 2;
    }
    if inputs.len() < 2 {
        return None;
    }
    let loaded = |name: &str| {
        program
            .classes
            .iter()
            .find(|c| c.loader == Loader::Bootstrap && c.class_name == name && c.init.initialized())
    };
    if inputs.iter().any(|v| matches!(v, Part::Decimal)) {
        loaded("java/lang/Integer")?;
    }
    let string = loaded("java/lang/String")?;
    let parent = program.classes.get(builder.super_class_id)?;
    if parent.loader != Loader::Bootstrap || parent.class_name != "java/lang/AbstractStringBuilder"
    {
        return None;
    }
    let plan = Plan {
        inputs,
        string: string.id,
        value: offset(string, "value", "[C")?,
        builder: Some((
            builder.id,
            offset(parent, "value", "[C")?,
            offset(parent, "count", "I")?,
        )),
    };
    for (i, arg) in args.into_iter().enumerate() {
        let value = f.uextend(I64, arg);
        f.store(value, out.slots, (i * 8) as i32);
    }
    out.access(f, r, code[0].pc, Operation::Append(plan), id);
    if out.classes.intrinsic_stats {
        for call in code[..end].iter().step_by(2) {
            if let Some((_, _, target)) = program
                .classes
                .cache(caller.id)
                .parameter_layouts
                .get(call.arg as usize)
                .and_then(|layout| layout.last_call)
            {
                out.count_intrinsic(f, target, None);
            }
        }
    }
    r.stack.pop();
    Some(end)
}

// 匹配完成之前只生成常量，不修改操作数栈或退出点。
pub(in crate::jit::compiler) fn emit(
    f: &mut Function,
    out: &mut Output,
    program: &Program,
    body: &Body,
    r: &mut Registers,
    code: &[Instruction],
    labels: &BTreeSet<usize>,
) -> Option<usize> {
    let caller = body.class;
    let reuse = code[0].op == 0xb6;
    let builder = if reuse {
        receiver(program, caller, &code[0])?
    } else {
        let id = *program
            .classes
            .cache(caller.id)
            .new_classes
            .get(&(code[0].arg as u16))?;
        program.classes.get(id)?
    };
    if builder.loader != Loader::Bootstrap
        || builder.class_name != "java/lang/StringBuilder"
        || builder.has_finalizer
        || !builder.init.initialized()
        || (!reuse && r.depth() + 2 > body.max_stack as usize)
    {
        return None;
    }
    let limit = code
        .iter()
        .enumerate()
        .skip(1)
        .take(64)
        .find(|(_, ins)| labels.contains(&ins.pc))
        .map_or(code.len().min(64), |(i, _)| i);
    let code = &code[..limit];
    if !reuse && code.get(1)?.op != 0x59 {
        return None;
    }
    let mut inputs = Vec::new();
    let mut existing = None;
    let mut end = if reuse {
        let [.., Reg(Ref, id), Reg(Ref, base)] = r.stack[..] else {
            return None;
        };
        if method(program, caller, builder, &code[0])?
            != ("append", "(Ljava/lang/String;)Ljava/lang/StringBuilder;")
        {
            return None;
        }
        let parent = program.classes.get(builder.super_class_id)?;
        if parent.loader != Loader::Bootstrap
            || parent.class_name != "java/lang/AbstractStringBuilder"
        {
            return None;
        }
        existing = Some((
            id,
            offset(parent, "value", "[C")?,
            offset(parent, "count", "I")?,
        ));
        inputs.push(Input {
            source: Source {
                base: Base::Register(base),
                fields: Vec::new(),
                kind: Ref,
            },
            index: None,
            part: Part::Text,
        });
        1
    } else if code.get(2)?.op == 0xb7 {
        if method(program, caller, builder, &code[2])? != ("<init>", "()V") {
            return None;
        }
        3
    } else {
        let (capacity, consumed) = input(f, r, program, body, builder, &code[2..], true)?;
        inputs.push(capacity);
        2 + consumed
    };
    let first = if reuse { 0 } else { inputs.len() };
    while inputs.len() - first < MAX_PARTS {
        let Some((input, consumed)) = input(f, r, program, body, builder, &code[end..], false)
        else {
            break;
        };
        inputs.push(input);
        end += consumed;
    }
    if inputs.len() - first < 2 {
        return None;
    }
    let loaded = |name: &str| {
        program
            .classes
            .iter()
            .find(|c| c.loader == Loader::Bootstrap && c.class_name == name && c.init.initialized())
    };
    if inputs.iter().any(|v| matches!(v.part, Part::Decimal)) {
        loaded("java/lang/Integer")?;
    }
    let string = loaded("java/lang/String")?;
    let result = if code.get(end).is_some_and(|i| {
        i.op == 0xb6
            && method(program, caller, builder, i) == Some(("toString", "()Ljava/lang/String;"))
    }) {
        end += 1;
        None
    } else {
        let parent = program.classes.get(builder.super_class_id)?;
        if parent.class_name != "java/lang/AbstractStringBuilder"
            || parent.loader != Loader::Bootstrap
        {
            return None;
        }
        Some((
            builder.id,
            offset(parent, "value", "[C")?,
            offset(parent, "count", "I")?,
        ))
    };
    if reuse && result.is_some() {
        return None;
    }
    let value = offset(string, "value", "[C")?;
    let plan = Plan {
        inputs: inputs.iter().map(|input| input.part).collect(),
        string: string.id,
        value,
        builder: result,
    };
    // 先完成全部检查再写临时槽。多个参数从同一接收者读字段时共用一次类型检查。
    if reuse {
        if !direct::supported(out, &plan) {
            return None;
        }
        out.scalars.forget(f);
    }
    let mut checked = Vec::new();
    let pc = code[0].pc;
    let mut read_source = |f: &mut Function, out: &mut Output, src: &Source| {
        let mut id = match &src.base {
            Base::Register(value) => *value,
            Base::Static(field) => {
                let raw = out.static_field(f, field.clone(), true);
                f.ireduce(I32, raw)
            }
        };
        for &(class, offset) in &src.fields {
            let ptr = match checked.iter().find(|&&(key, _)| key == (id, class)) {
                Some(&(_, ptr)) => ptr,
                None => {
                    let this = out.receiver(f, r, pc, id, class, None);
                    let ptr = out.address(f, this.offset);
                    checked.push(((id, class), ptr));
                    ptr
                }
            };
            let pos = crate::runtime::heap::OBJECT_HEADER_SIZE + offset;
            id = heap::load(f, ptr, pos as i32, I32);
        }
        id
    };
    let mut args = Vec::with_capacity(inputs.len());
    for input in &inputs {
        let mut arg = read_source(f, out, &input.source);
        if let Some(index) = &input.index {
            let index = read_source(f, out, index);
            let mut tmp = Registers {
                locals: Vec::new(),
                stack: vec![Reg(Ref, arg), Reg(Int, index)],
                fuel: r.fuel,
            };
            // 参数类型已在匹配时检查，aaload 失败时从 new 重新解释。
            out.array_at(f, &mut tmp, 0x32, pc, r)
                .expect("checked aaload operands");
            arg = tmp.stack[0].1;
        }
        args.push(arg);
    }
    let is_string = plan.builder.is_none();
    // aastore 目标若已在栈上，提前验证 String[] 或 Object[] 和下标。失败时回到
    // 拼接开始处，由解释器按原顺序处理拼接副作用和存储异常。
    let dest = if is_string && code.get(end).is_some_and(|i| i.op == 0x53) {
        let top = r.stack.len() - if reuse { 2 } else { 0 };
        destination(f, out, r, pc, string.id, &r.stack[..top])
    } else {
        None
    };
    let done = direct::emit(
        f,
        out,
        &plan,
        &args,
        existing.map(|(id, value, count)| (id, builder.id as u32, value, count)),
    );
    for (i, arg) in args.into_iter().enumerate() {
        let value = f.uextend(I64, arg);
        f.store(value, out.slots, (i * 8) as i32);
    }
    if let Some((id, value, count)) = existing {
        out.access(
            f,
            r,
            pc,
            Operation::Reuse(plan, builder.id, value, count),
            id,
        );
        r.stack.truncate(r.stack.len() - 2);
    } else {
        let zero = f.iconst(I32, 0);
        out.access(f, r, pc, Operation::Concat(plan), zero);
    }
    let result = read(f, out.slots, 0, Ref);
    if let Some(done) = done {
        f.jump(done, &[result.1]);
        f.switch_to_block(done);
        r.stack.push(Reg(Ref, f.block_params(done)[0]));
    } else {
        r.stack.push(result);
    }
    if let Some(target) = dest {
        let value = r.stack.last().unwrap().1;
        out.store_refs(f, target, value, 0, 1);
        r.stack.truncate(r.stack.len() - 3);
        end += 1;
    } else if is_string {
        out.known_types
            .insert(r.stack.last().unwrap().1, "Ljava/lang/String;".into());
    }
    Some(end)
}

// 两个 String 都已检查类型。长串、null 或无法直接分配时仍走下面的 Java 调用。
pub(in crate::jit::compiler) fn string_call(
    f: &mut Function,
    out: &mut Output,
    r: &Registers,
    pc: usize,
    class: &Class,
    args: &Registers,
    join: Block,
) {
    let Some(value) = offset(class, "value", "[C") else {
        return;
    };
    let [Reg(Ref, left), Reg(Ref, right)] = args.locals[..] else {
        return;
    };
    let plan = Plan {
        inputs: vec![Part::Text, Part::Text],
        string: class.id,
        value,
        builder: None,
    };
    if let Some(done) = direct::emit(f, out, &plan, &[left, right], None) {
        let resume = f.create_block();
        f.jump(resume, &[]);
        f.switch_to_block(done);
        let result = f.block_params(done)[0];
        f.jump(join, &[r.fuel, result]);
        f.switch_to_block(resume);
    }
    let suffix = f.uextend(I64, right);
    f.store(suffix, out.slots, 0);
    out.access(f, r, pc, Operation::StringConcat(class.id, value), left);
    let result = read(f, out.slots, 0, Ref).1;
    let slow = f.create_block();
    f.brif(result, join, &[r.fuel, result], slow, &[]);
    f.switch_to_block(slow);
}

fn destination(
    f: &mut Function,
    out: &mut Output,
    r: &Registers,
    pc: usize,
    string: usize,
    stack: &[Reg],
) -> Option<heap::ArraySlot> {
    let [.., Reg(Ref, array), Reg(Int, index)] = stack else {
        return None;
    };
    let ptr = out.string_element(f, r, pc, *array, *index, string)?;
    Some(heap::ArraySlot {
        ptr,
        array: *array,
        index: *index,
    })
}

// String.concat 后紧跟 aastore。成功路径无需再走普通调用的参数检查。
pub(in crate::jit::compiler) fn store_join(
    f: &mut Function,
    out: &mut Output,
    program: &Program,
    body: &Body,
    r: &mut Registers,
    ins: &Instruction,
) -> Option<()> {
    let class = receiver(program, body.class, ins)?;
    if class.loader != Loader::Bootstrap
        || class.class_name != "java/lang/String"
        || method(program, body.class, class, ins)?
            != ("concat", "(Ljava/lang/String;)Ljava/lang/String;")
    {
        return None;
    }
    let [prefix @ .., Reg(Ref, left), Reg(Ref, right)] = &r.stack[..] else {
        return None;
    };
    let value = offset(class, "value", "[C")?;
    let plan = Plan {
        inputs: vec![Part::Text, Part::Text],
        string: class.id,
        value,
        builder: None,
    };
    let dst = destination(f, out, r, ins.pc, class.id, prefix)?;
    let done = direct::emit(f, out, &plan, &[*left, *right], None);
    let suffix = f.uextend(I64, *right);
    f.store(suffix, out.slots, 0);
    out.access(
        f,
        r,
        ins.pc,
        Operation::StringConcat(class.id, value),
        *left,
    );
    let result = read(f, out.slots, 0, Ref).1;
    out.guard(f, result, r, ins.pc);
    let result = if let Some(done) = done {
        f.jump(done, &[result]);
        f.switch_to_block(done);
        f.block_params(done)[0]
    } else {
        result
    };
    out.store_refs(f, dst, result, 0, 1);
    r.stack.truncate(r.stack.len() - 4);
    Some(())
}
