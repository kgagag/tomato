//! 为短拼接直接生成长度计算和 UTF-16 复制指令。
use super::*;
use crate::runtime::heap::CLASS_SHIFT;

fn text(
    f: &mut FunctionBuilder,
    out: &Output,
    plan: &Plan,
    id: Value,
    slow: Block,
) -> (Value, Value) {
    let ptr = out.pointer(f, id, slow);
    let tag = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
    let ok = f
        .ins()
        .icmp_imm(IntCC::Equal, tag, (plan.string << CLASS_SHIFT) as i64);
    heap::check(f, ok, slow);
    let array = heap::load(f, ptr, 4 + plan.value as i32, I32);
    let ptr = out.pointer(f, array, slow);
    let tag = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
    let ok = f.ins().icmp_imm(IntCC::Equal, tag, 0x501);
    heap::check(f, ok, slow);
    let len = f.ins().load(I32, MemFlagsData::new(), ptr, 4);
    (f.ins().iadd_imm(ptr, 8), f.ins().uextend(I64, len))
}

// 数组按八字节对齐。每轮读取八个码元，尾段按四个码元读取（含填充），在
// 写入分隔符、后缀以及 String 头之前完成。后缀最多多写六字节，
// 这也是要求 String.value 紧跟对象头并且最后再写它的原因。
fn copy(f: &mut FunctionBuilder, src: Value, dst: Value, len: Value) {
    let head = f.create_block();
    let tail = f.create_block();
    let last = f.create_block();
    let next = f.create_block();
    f.append_block_param(head, I64);
    f.append_block_param(tail, I64);
    let bytes = f.ins().ishl_imm(len, 1);
    let zero = f.ins().iconst(I64, 0);
    let pairs = f.ins().iadd_imm(bytes, 6);
    let end = f.ins().band_imm(pairs, -16);
    f.ins()
        .brif(end, head, &[zero.into()], tail, &[zero.into()]);
    f.switch_to_block(head);
    let offset = f.block_params(head)[0];
    let source = f.ins().iadd(src, offset);
    let target = f.ins().iadd(dst, offset);
    for i in [0, 4, 8, 12] {
        let v = f
            .ins()
            .load(I32, MemFlagsData::new().with_aligned(), source, i);
        f.ins().store(MemFlagsData::new(), v, target, i);
    }
    let n = f.ins().iadd_imm(offset, 16);
    let more = f.ins().icmp(IntCC::UnsignedLessThan, n, end);
    f.ins().brif(more, head, &[n.into()], tail, &[n.into()]);
    f.switch_to_block(tail);
    let pos = f.block_params(tail)[0];
    let more = f.ins().icmp(IntCC::UnsignedLessThan, pos, bytes);
    f.ins().brif(more, last, &[], next, &[]);
    f.switch_to_block(last);
    let source = f.ins().iadd(src, pos);
    let target = f.ins().iadd(dst, pos);
    for i in [0, 4] {
        let v = f
            .ins()
            .load(I32, MemFlagsData::new().with_aligned(), source, i);
        f.ins().store(MemFlagsData::new(), v, target, i);
    }
    f.ins().jump(next, &[]);
    f.switch_to_block(next);
}

pub(super) fn supported(out: &Output, plan: &Plan) -> bool {
    if out.concurrent_gc
        || !out.classes[plan.string].wide_offsets.is_empty()
        || plan.builder.is_some()
        || plan.value != 0
        || cfg!(target_endian = "big")
    {
        return false;
    }
    let first = usize::from(matches!(plan.inputs.first(), Some(Part::Capacity)));
    let [Part::Text, middle @ .., Part::Text] = &plan.inputs[first..] else {
        return false;
    };
    middle.len() <= 6
        && middle.iter().all(|p| !matches!(p, Part::Capacity))
        && middle.iter().filter(|p| matches!(p, Part::Text)).count() <= 1
}

pub(super) fn emit(
    f: &mut FunctionBuilder,
    out: &Output,
    plan: &Plan,
    args: &[Value],
    existing: Option<(Value, u32, u32, u32)>,
) -> Option<Block> {
    if !supported(out, plan) {
        return None;
    }
    let first = usize::from(matches!(plan.inputs.first(), Some(Part::Capacity)));
    let middle = &plan.inputs[first + 1..plan.inputs.len() - 1];
    let slow = f.create_block();
    f.set_cold_block(slow);
    let done = f.create_block();
    f.append_block_param(done, I32);
    if first != 0 {
        let ok = f
            .ins()
            .icmp_imm(IntCC::UnsignedLessThanOrEqual, args[0], 256);
        heap::check(f, ok, slow);
    }
    enum Piece {
        Char(Value),
        Digits {
            high: Value,
            low: Value,
            extra: Value,
        },
        Text {
            src: Value,
            len: Value,
        },
    }
    let mut pieces = Vec::new();
    let mut fixed = 0;
    for (i, p) in middle.iter().enumerate() {
        let v = args[first + i + 1];
        if matches!(p, Part::Text) {
            let (src, len) = text(f, out, plan, v, slow);
            pieces.push(Piece::Text { src, len });
            continue;
        }
        fixed += 1;
        let piece = if matches!(p, Part::Decimal) {
            let ok = f.ins().icmp_imm(IntCC::UnsignedLessThan, v, 100);
            heap::check(f, ok, slow);
            let two = f.ins().icmp_imm(IntCC::UnsignedGreaterThanOrEqual, v, 10);
            let extra = f.ins().uextend(I64, two);
            // 0..99 范围内 floor(x * 205 / 2048) 等于 floor(x / 10)。
            let scaled = f.ins().imul_imm(v, 205);
            let tens = f.ins().ushr_imm(scaled, 11);
            let base = f.ins().imul_imm(tens, 10);
            let ones = f.ins().isub(v, base);
            let high = f.ins().iadd_imm(tens, 48);
            let low = f.ins().iadd_imm(ones, 48);
            Piece::Digits { high, low, extra }
        } else {
            Piece::Char(v)
        };
        pieces.push(piece);
    }
    let (a, n) = text(f, out, plan, args[first], slow);
    let (b, m) = text(f, out, plan, *args.last().unwrap(), slow);
    // 空后缀的 String.concat 必须保留原对象身份。
    heap::check(f, m, slow);
    // 最多三段 u32 长度在 64 位上求和，一次检查总长后再缩窄。
    let len = f.ins().iadd(n, m);
    let mut len = f.ins().iadd_imm(len, fixed);
    for piece in &pieces {
        if let Piece::Digits { extra: width, .. } | Piece::Text { len: width, .. } = piece {
            len = f.ins().iadd(len, *width);
        }
    }
    let ok = f.ins().icmp_imm(IntCC::UnsignedLessThanOrEqual, len, 256);
    heap::check(f, ok, slow);
    let len = f.ins().ireduce(I32, len);
    let reuse = existing.map(|(id, class, value, count)| {
        let ptr = out.pointer(f, id, slow);
        let tag = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
        let ok = f
            .ins()
            .icmp_imm(IntCC::Equal, tag, i64::from(class) << CLASS_SHIFT);
        heap::check(f, ok, slow);
        let used = heap::load(f, ptr, count as i32 + 4, I32);
        let ok = f.ins().icmp_imm(IntCC::Equal, used, 0);
        heap::check(f, ok, slow);
        let buf = heap::load(f, ptr, value as i32 + 4, I32);
        let target = out.pointer(f, buf, slow);
        let tag = f.ins().load(I32, MemFlagsData::new(), target, 0);
        let ok = f.ins().icmp_imm(IntCC::Equal, tag, 0x501);
        heap::check(f, ok, slow);
        let capacity = f.ins().load(I32, MemFlagsData::new(), target, 4);
        let ok = f
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, capacity, len);
        heap::check(f, ok, slow);
        (ptr, count, f.ins().iadd_imm(target, 8))
    });
    let (result, dst, array, cursor, object) = reserve(f, out, plan, len, slow);
    copy(f, a, dst, n);
    let size = f.ins().ishl_imm(n, 1);
    let mut mid = f.ins().iadd(dst, size);
    for piece in pieces {
        let ch = match piece {
            Piece::Text { src, len } => {
                copy(f, src, mid, len);
                let bytes = f.ins().ishl_imm(len, 1);
                mid = f.ins().iadd(mid, bytes);
                continue;
            }
            Piece::Digits { high, low, extra } => {
                f.ins().istore16(MemFlagsData::new(), high, mid, 0);
                let step = f.ins().ishl_imm(extra, 1);
                mid = f.ins().iadd(mid, step);
                low
            }
            Piece::Char(v) => v,
        };
        f.ins().istore16(MemFlagsData::new(), ch, mid, 0);
        mid = f.ins().iadd_imm(mid, 2);
    }
    copy(f, b, mid, m);
    let flags = MemFlagsData::new();
    let b = out.address(f, object);
    let tag = f.ins().iconst(I32, (plan.string << CLASS_SHIFT) as i64);
    f.ins().store(flags, tag, b, 0);
    f.ins().store(flags, array, b, 4);
    tlab::publish(f, out, array, cursor);
    tlab::publish(f, out, result, object);
    if let Some((ptr, count, buf)) = reuse {
        write_back(f, dst, buf, len);
        let addr = f.ins().iadd_imm(ptr, i64::from(count) + 4);
        f.ins().atomic_store(flags, len, addr);
    }
    f.ins().jump(done, &[result.into()]);
    f.switch_to_block(slow);
    Some(done)
}

// 已经可见的构建器按 32 位原子字更新。奇数长度的最后一个字符
// 用窄字段 CAS 保留同一字中另一个字符，绝不写入数组边界外。
fn write_back(f: &mut FunctionBuilder, src: Value, dst: Value, len: Value) {
    let head = f.create_block();
    let tail = f.create_block();
    let last = f.create_block();
    let done = f.create_block();
    f.append_block_param(head, I64);
    let units = f.ins().uextend(I64, len);
    let bytes = f.ins().ishl_imm(units, 1);
    let end = f.ins().band_imm(bytes, -4);
    let zero = f.ins().iconst(I64, 0);
    f.ins().brif(end, head, &[zero.into()], tail, &[]);
    f.switch_to_block(head);
    let offset = f.block_params(head)[0];
    let a = f.ins().iadd(src, offset);
    let b = f.ins().iadd(dst, offset);
    let v = f.ins().load(I32, MemFlagsData::new().with_aligned(), a, 0);
    f.ins().atomic_store(MemFlagsData::new(), v, b);
    let n = f.ins().iadd_imm(offset, 4);
    let more = f.ins().icmp(IntCC::UnsignedLessThan, n, end);
    f.ins().brif(more, head, &[n.into()], tail, &[]);
    f.switch_to_block(tail);
    let odd = f.ins().band_imm(len, 1);
    f.ins().brif(odd, last, &[], done, &[]);
    f.switch_to_block(last);
    let a = f.ins().iadd(src, end);
    let b = f.ins().iadd(dst, end);
    let v = f.ins().uload16(I32, MemFlagsData::new(), a, 0);
    heap::store(f, b, 0, I16, Reg(Int, v));
    f.ins().jump(done, &[]);
    f.switch_to_block(done);
}

// 算完总长度后才从 TLAB 取两个编号。任何检查失败都不修改分配状态。
fn reserve(
    f: &mut FunctionBuilder,
    out: &Output,
    plan: &Plan,
    len: Value,
    slow: Block,
) -> (Value, Value, Value, Value, Value) {
    let layout = &out.classes[plan.string];
    let size = tlab::array_size(f, len, 2);
    let bytes = f.ins().iadd_imm(
        size,
        i64::from((layout.instance_size + 4).next_multiple_of(8)),
    );
    let (cursor, [id, array]) = tlab::reserve(f, out, bytes, slow);
    let object = f.ins().iadd(cursor, size);
    let flags = MemFlagsData::new();
    let a = out.address(f, cursor);
    let tag = f.ins().iconst(I32, 0x501);
    f.ins().store(flags, tag, a, 0);
    f.ins().store(flags, len, a, 4);
    (id, f.ins().iadd_imm(a, 8), array, cursor, object)
}
