//! 在当前线程分配区内直接生成长度计算和 UTF-16 复制指令。
use super::*;
use crate::runtime::heap::CLASS_SHIFT;

fn text(f: &mut Function, out: &Output, plan: &Plan, id: Value, slow: Block) -> (Value, Value) {
    let ptr = out.pointer(f, id, slow);
    let tag = f.load(I32, Memory::Plain, ptr, 0);
    let ok = f.icmp_imm(IntCC::Equal, tag, (plan.string << CLASS_SHIFT) as i64);
    heap::check(f, ok, slow);
    let array = heap::load(f, ptr, 4 + plan.value as i32, I32);
    let ptr = out.pointer(f, array, slow);
    let tag = f.load(I32, Memory::Plain, ptr, 0);
    let ok = f.icmp_imm(IntCC::Equal, tag, 5);
    heap::check(f, ok, slow);
    let len = f.load(I32, Memory::Plain, ptr, 4);
    (f.iadd_imm(ptr, 8), f.uextend(I64, len))
}

// 数组按八字节对齐。每轮读取八个码元，尾段按四个码元读取（含填充），在
// 写入分隔符、后缀以及 String 头之前完成。后缀最多多写六字节，
// 这也是要求 String.value 紧跟对象头并且最后再写它的原因。
fn copy(f: &mut Function, src: Value, dst: Value, len: Value) {
    let head = f.create_block();
    let tail = f.create_block();
    let last = f.create_block();
    let next = f.create_block();
    f.append_block_param(head, I64);
    f.append_block_param(tail, I64);
    let bytes = f.ishl_imm(len, 1);
    let zero = f.iconst(I64, 0);
    let pairs = f.iadd_imm(bytes, 6);
    let end = f.band_imm(pairs, -16);
    f.brif(end, head, &[zero], tail, &[zero]);
    f.switch_to_block(head);
    let offset = f.block_params(head)[0];
    let source = f.iadd(src, offset);
    let target = f.iadd(dst, offset);
    for i in [0, 4, 8, 12] {
        let v = f.load(I32, Memory::Plain, source, i);
        f.store(v, target, i);
    }
    let n = f.iadd_imm(offset, 16);
    let more = f.icmp(IntCC::UnsignedLessThan, n, end);
    f.brif(more, head, &[n], tail, &[n]);
    f.switch_to_block(tail);
    let pos = f.block_params(tail)[0];
    let more = f.icmp(IntCC::UnsignedLessThan, pos, bytes);
    f.brif(more, last, &[], next, &[]);
    f.switch_to_block(last);
    let source = f.iadd(src, pos);
    let target = f.iadd(dst, pos);
    for i in [0, 4] {
        let v = f.load(I32, Memory::Plain, source, i);
        f.store(v, target, i);
    }
    f.jump(next, &[]);
    f.switch_to_block(next);
}

// 从末尾向前填十进制数字。正数覆盖开头的负号，负数保留它。
// 对绝对值使用无符号除法，Integer.MIN_VALUE 同样可表示。
fn write_decimal(f: &mut Function, dst: Value, end: Value, v: Value) {
    let head = f.create_block();
    let done = f.create_block();
    f.append_block_param(head, I32);
    f.append_block_param(head, I64);
    let minus = f.iconst(I32, i64::from(b'-'));
    f.istore16(minus, dst, 0);
    let magnitude = f.iabs(v);
    f.jump(head, &[magnitude, end]);
    f.switch_to_block(head);
    let value = f.block_params(head)[0];
    let pos = f.block_params(head)[1];
    let prev = f.iadd_imm(pos, -2);
    let ten = f.iconst(I32, 10);
    let rest = f.udiv(value, ten);
    let base = f.imul_imm(rest, 10);
    let digit = f.isub(value, base);
    let unit = f.iadd_imm(digit, i64::from(b'0'));
    f.istore16(unit, prev, 0);
    f.brif(rest, head, &[rest, prev], done, &[]);
    f.switch_to_block(done);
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
    let parts = &plan.inputs[first..];
    matches!(parts.first(), Some(Part::Text))
        && parts.len() <= 8
        && parts.iter().filter(|p| matches!(p, Part::Text)).count() <= 3
}

pub(super) fn emit(
    f: &mut Function,
    out: &Output,
    plan: &Plan,
    args: &[Value],
    existing: Option<(Value, u32, u32, u32)>,
) -> Option<Block> {
    if !supported(out, plan) {
        return None;
    }
    let first = usize::from(matches!(plan.inputs.first(), Some(Part::Capacity)));
    let slow = f.create_block();
    f.set_cold_block(slow);
    let done = f.create_block();
    f.append_block_param(done, I32);
    if first != 0 {
        let ok = f.icmp_imm(IntCC::UnsignedLessThanOrEqual, args[0], 256);
        heap::check(f, ok, slow);
    }
    // 先读取并检查全部输入。总长度用 64 位累加，预留成功后不能再回退。
    let mut pieces = Vec::new();
    let mut len = f.iconst(I64, 0);
    for (i, &part) in plan.inputs.iter().enumerate().skip(first) {
        let arg = args[i];
        let (value, width) = match part {
            Part::Text => {
                let (src, n) = text(f, out, plan, arg, slow);
                // 两个字符串也可能来自 String.concat，空后缀应返回原对象。
                if i == 1 && plan.inputs.len() == 2 {
                    heap::check(f, n, slow);
                }
                (src, n)
            }
            Part::Unit => (arg, f.iconst(I64, 1)),
            Part::Decimal => {
                let width = abi::helper(
                    f,
                    crate::jit::concat::decimal_len as *const () as usize,
                    &[(I32, arg)],
                    I64,
                );
                (arg, width)
            }
            Part::Capacity => unreachable!("capacity handled before appends"),
        };
        len = f.iadd(len, width);
        pieces.push((part, value, width));
    }
    // 在缩窄前检查数组长度，实际空间是否足够由 reserve 检查。
    let ok = f.icmp_imm(IntCC::UnsignedLessThanOrEqual, len, i64::from(i32::MAX - 8));
    heap::check(f, ok, slow);
    let len = f.ireduce(I32, len);
    let reuse = existing.map(|(id, class, value, count)| {
        let ptr = out.pointer(f, id, slow);
        let tag = f.load(I32, Memory::Plain, ptr, 0);
        let ok = f.icmp_imm(IntCC::Equal, tag, i64::from(class) << CLASS_SHIFT);
        heap::check(f, ok, slow);
        let used = heap::load(f, ptr, count as i32 + 4, I32);
        let ok = f.icmp_imm(IntCC::Equal, used, 0);
        heap::check(f, ok, slow);
        let buf = heap::load(f, ptr, value as i32 + 4, I32);
        let target = out.pointer(f, buf, slow);
        let tag = f.load(I32, Memory::Plain, target, 0);
        let ok = f.icmp_imm(IntCC::Equal, tag, 5);
        heap::check(f, ok, slow);
        let capacity = f.load(I32, Memory::Plain, target, 4);
        let ok = f.icmp(IntCC::UnsignedGreaterThanOrEqual, capacity, len);
        heap::check(f, ok, slow);
        (ptr, count, f.iadd_imm(target, 8))
    });
    let (result, dst, array, object) = reserve(f, out, plan, len, slow);
    let mut pos = dst;
    for (part, value, width) in pieces {
        let bytes = f.ishl_imm(width, 1);
        let end = f.iadd(pos, bytes);
        match part {
            Part::Text => copy(f, value, pos, width),
            Part::Unit => {
                f.istore16(value, pos, 0);
            }
            Part::Decimal => write_decimal(f, pos, end, value),
            Part::Capacity => unreachable!("capacity handled before appends"),
        }
        pos = end;
    }
    let b = out.tlab_address(f, object);
    let tag = f.iconst(I32, (plan.string << CLASS_SHIFT) as i64);
    f.store(tag, b, 0);
    f.store(array, b, 4);
    tlab::publish(f, out, array);
    tlab::publish(f, out, result);
    if let Some((ptr, count, buf)) = reuse {
        write_back(f, dst, buf, len);
        let addr = f.iadd_imm(ptr, i64::from(count) + 4);
        f.atomic_store(len, addr);
    }
    f.jump(done, &[result]);
    f.switch_to_block(slow);
    Some(done)
}

// 已经可见的构建器按 32 位原子字更新。奇数长度的最后一个字符
// 用窄字段 CAS 保留同一字中另一个字符，绝不写入数组边界外。
fn write_back(f: &mut Function, src: Value, dst: Value, len: Value) {
    let head = f.create_block();
    let tail = f.create_block();
    let last = f.create_block();
    let done = f.create_block();
    f.append_block_param(head, I64);
    let units = f.uextend(I64, len);
    let bytes = f.ishl_imm(units, 1);
    let end = f.band_imm(bytes, -4);
    let zero = f.iconst(I64, 0);
    f.brif(end, head, &[zero], tail, &[]);
    f.switch_to_block(head);
    let offset = f.block_params(head)[0];
    let a = f.iadd(src, offset);
    let b = f.iadd(dst, offset);
    let v = f.load(I32, Memory::Plain, a, 0);
    f.atomic_store(v, b);
    let n = f.iadd_imm(offset, 4);
    let more = f.icmp(IntCC::UnsignedLessThan, n, end);
    f.brif(more, head, &[n], tail, &[]);
    f.switch_to_block(tail);
    let odd = f.band_imm(len, 1);
    f.brif(odd, last, &[], done, &[]);
    f.switch_to_block(last);
    let a = f.iadd(src, end);
    let b = f.iadd(dst, end);
    let v = f.uload16(I32, a, 0);
    heap::store(f, b, 0, I16, Reg(Int, v));
    f.jump(done, &[]);
    f.switch_to_block(done);
}

// 算完总长度后才在 TLAB 中一次分配数组和字符串。任何检查失败都不修改分配状态。
fn reserve(
    f: &mut Function,
    out: &Output,
    plan: &Plan,
    len: Value,
    slow: Block,
) -> (Value, Value, Value, Value) {
    let layout = &out.classes[plan.string];
    let size = tlab::array_size(f, len, 2);
    let bytes = f.iadd_imm(
        size,
        i64::from((layout.instance_size + 4).next_multiple_of(8)),
    );
    let cursor = tlab::reserve(f, out, bytes, slow);
    let object = f.iadd(cursor, size);
    let id = tlab::encode(f, object);
    let array = tlab::encode(f, cursor);
    let a = out.tlab_address(f, cursor);
    let tag = f.iconst(I32, 5);
    f.store(tag, a, 0);
    f.store(len, a, 4);
    (id, f.iadd_imm(a, 8), array, object)
}
