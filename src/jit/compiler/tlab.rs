//! Full GC 下，直接在当前线程的已清零分配区中创建对象。只在检查全部通过后
//! 提交指针和编号，直到所有头部写入、编号发布完成之前不允许出现安全点。
use super::*;
use crate::jit::runtime::Runtime;
use crate::runtime::heap::{
    primitive_width, reference_array_tag, Tlab, ARRAY_HEADER_SIZE, PRESENT,
};
use std::mem::offset_of;

// 编号已预留，发布地址前对象头必须初始化完毕。
pub(super) fn publish(f: &mut FunctionBuilder, out: &Output, id: Value, pos: Value) {
    let map = f.ins().load(
        I64,
        MemFlagsData::trusted().with_readonly().with_can_move(),
        out.table,
        offset_of!(Runtime, map) as i32,
    );
    let id = f.ins().uextend(I64, id);
    let delta = f.ins().ishl_imm(id, 2);
    let entry = f.ins().iadd(map, delta);
    let pos = f.ins().ireduce(I32, pos);
    let bits = f.ins().bor_imm(pos, PRESENT as i64);
    f.ins().atomic_store(MemFlagsData::new(), bits, entry);
}

pub(super) fn array_size(f: &mut FunctionBuilder, len: Value, width: u32) -> Value {
    // 无符号扩展使负长度必定超过 TLAB。64 位计算避免长度乘宽度回绕。
    let units = f.ins().uextend(I64, len);
    let bytes = f.ins().ishl_imm(units, width.trailing_zeros() as i64);
    let size = f.ins().iadd_imm(bytes, i64::from(ARRAY_HEADER_SIZE) + 7);
    f.ins().band_imm(size, -8)
}

pub(super) fn reserve<const N: usize>(
    f: &mut FunctionBuilder,
    out: &Output,
    bytes: Value,
    slow: Block,
) -> (Value, [Value; N]) {
    debug_assert!(N > 0 && !out.concurrent_gc);
    let base = f.ins().iadd_imm(out.heap, offset_of!(Heap, local) as i64);
    let flags = MemFlagsData::new();
    let epoch = f
        .ins()
        .load(I64, flags, base, offset_of!(Tlab, epoch) as i32);
    let current = f.ins().load(
        I64,
        MemFlagsData::trusted().with_readonly().with_can_move(),
        out.table,
        offset_of!(Runtime, epoch) as i32,
    );
    let valid = f.ins().icmp(IntCC::Equal, epoch, current);
    heap::check(f, valid, slow);
    let count = f
        .ins()
        .load(I64, flags, base, offset_of!(Tlab, count) as i32);
    let enough = f
        .ins()
        .icmp_imm(IntCC::UnsignedGreaterThanOrEqual, count, N as i64);
    heap::check(f, enough, slow);
    let cursor = f
        .ins()
        .load(I64, flags, base, offset_of!(Tlab, cursor) as i32);
    let end = f.ins().load(I64, flags, base, offset_of!(Tlab, end) as i32);
    let next = f.ins().iadd(cursor, bytes);
    let fits = f.ins().icmp(IntCC::UnsignedLessThanOrEqual, next, end);
    heap::check(f, fits, slow);
    let count = f.ins().iadd_imm(count, -(N as i64));
    let delta = f.ins().ishl_imm(count, 2);
    let ids = f.ins().iadd(base, delta);
    let reserved = std::array::from_fn(|i| {
        f.ins()
            .load(I32, flags, ids, (offset_of!(Tlab, ids) + 4 * i) as i32)
    });
    f.ins()
        .store(flags, count, base, offset_of!(Tlab, count) as i32);
    f.ins()
        .store(flags, next, base, offset_of!(Tlab, cursor) as i32);
    (cursor, reserved)
}

// long[] 和 double[] 在分配时还要登记 64 位槽。并发收集器必须通知标记器。
pub(super) fn array(
    f: &mut FunctionBuilder,
    out: &Output,
    op: &Operation,
    len: Value,
) -> Option<(Block, u32)> {
    if !out.optimized || out.concurrent_gc {
        return None;
    }
    let (tag, width) = match *op {
        Operation::BasicArray(atype) if primitive_width(atype) < 8 => {
            ((u32::from(atype) << 8) | 1, primitive_width(atype))
        }
        Operation::ReferenceArray { class, rank, atype } => {
            (reference_array_tag(class, rank, atype), 4)
        }
        _ => return None,
    };
    let slow = f.create_block();
    f.set_cold_block(slow);
    let done = f.create_block();
    f.append_block_param(done, I32);
    let size = array_size(f, len, width);
    let (cursor, [id]) = reserve(f, out, size, slow);
    let ptr = out.address(f, cursor);
    let header = f.ins().iconst(I32, i64::from(tag));
    f.ins().store(MemFlagsData::new(), header, ptr, 0);
    f.ins().store(MemFlagsData::new(), len, ptr, 4);
    publish(f, out, id, cursor);
    f.ins().jump(done, &[id.into()]);
    f.switch_to_block(slow);
    Some((done, tag))
}
