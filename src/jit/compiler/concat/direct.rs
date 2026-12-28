//! 在当前线程分配区内直接生成长度计算和 UTF-16 复制指令。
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
    let ok = f.ins().icmp_imm(IntCC::Equal, tag, 5);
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

// 从末尾向前填十进制数字。正数覆盖开头的负号，负数保留它。
// 对绝对值使用无符号除法，Integer.MIN_VALUE 同样可表示。
fn write_decimal(f: &mut FunctionBuilder, dst: Value, end: Value, v: Value) {
    let head = f.create_block();
    let done = f.create_block();
    f.append_block_param(head, I32);
    f.append_block_param(head, I64);
    let minus = f.ins().iconst(I32, i64::from(b'-'));
    f.ins().istore16(MemFlagsData::new(), minus, dst, 0);
    let magnitude = f.ins().iabs(v);
    f.ins().jump(head, &[magnitude.into(), end.into()]);
    f.switch_to_block(head);
    let value = f.block_params(head)[0];
    let pos = f.block_params(head)[1];
    let prev = f.ins().iadd_imm(pos, -2);
    let ten = f.ins().iconst(I32, 10);
    let rest = f.ins().udiv(value, ten);
    let base = f.ins().imul_imm(rest, 10);
    let digit = f.ins().isub(value, base);
    let unit = f.ins().iadd_imm(digit, i64::from(b'0'));
    f.ins().istore16(MemFlagsData::new(), unit, prev, 0);
    f.ins()
        .brif(rest, head, &[rest.into(), prev.into()], done, &[]);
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
    // 先读取并检查全部输入。总长度用 64 位累加，预留成功后不能再回退。
    let mut pieces = Vec::new();
    let mut len = f.ins().iconst(I64, 0);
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
            Part::Unit => (arg, f.ins().iconst(I64, 1)),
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
        len = f.ins().iadd(len, width);
        pieces.push((part, value, width));
    }
    // 在缩窄前检查数组长度，实际空间是否足够由 reserve 检查。
    let ok = f
        .ins()
        .icmp_imm(IntCC::UnsignedLessThanOrEqual, len, i64::from(i32::MAX - 8));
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
        let ok = f.ins().icmp_imm(IntCC::Equal, tag, 5);
        heap::check(f, ok, slow);
        let capacity = f.ins().load(I32, MemFlagsData::new(), target, 4);
        let ok = f
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, capacity, len);
        heap::check(f, ok, slow);
        (ptr, count, f.ins().iadd_imm(target, 8))
    });
    let (result, dst, array, object) = reserve(f, out, plan, len, slow);
    let mut pos = dst;
    for (part, value, width) in pieces {
        let bytes = f.ins().ishl_imm(width, 1);
        let end = f.ins().iadd(pos, bytes);
        match part {
            Part::Text => copy(f, value, pos, width),
            Part::Unit => {
                f.ins().istore16(MemFlagsData::new(), value, pos, 0);
            }
            Part::Decimal => write_decimal(f, pos, end, value),
            Part::Capacity => unreachable!("capacity handled before appends"),
        }
        pos = end;
    }
    let flags = MemFlagsData::new();
    let b = out.address(f, object);
    let tag = f.ins().iconst(I32, (plan.string << CLASS_SHIFT) as i64);
    f.ins().store(flags, tag, b, 0);
    f.ins().store(flags, array, b, 4);
    tlab::publish(f, out, array);
    tlab::publish(f, out, result);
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

// 算完总长度后才在 TLAB 中一次分配数组和字符串。任何检查失败都不修改分配状态。
fn reserve(
    f: &mut FunctionBuilder,
    out: &Output,
    plan: &Plan,
    len: Value,
    slow: Block,
) -> (Value, Value, Value, Value) {
    let layout = &out.classes[plan.string];
    let size = tlab::array_size(f, len, 2);
    let bytes = f.ins().iadd_imm(
        size,
        i64::from((layout.instance_size + 4).next_multiple_of(8)),
    );
    let cursor = tlab::reserve(f, out, bytes, slow);
    let object = f.ins().iadd(cursor, size);
    let id = tlab::encode(f, object);
    let array = tlab::encode(f, cursor);
    let flags = MemFlagsData::new();
    let a = out.address(f, cursor);
    let tag = f.ins().iconst(I32, 5);
    f.ins().store(flags, tag, a, 0);
    f.ins().store(flags, len, a, 4);
    (id, f.ins().iadd_imm(a, 8), array, object)
}
