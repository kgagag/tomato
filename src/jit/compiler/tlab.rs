//! Full GC 下，在本线程已经清零的分配区内移动游标。对象头初始化后才发布起始位。
use super::*;
use crate::jit::runtime::Runtime;
use crate::runtime::heap::{primitive_width, reference_array_tag, Tlab, ARRAY_HEADER_SIZE};
use std::mem::offset_of;

pub(super) fn encode(f: &mut FunctionBuilder, pos: Value) -> Value {
    let n = f.ins().ushr_imm(pos, 3);
    let id = f.ins().iadd_imm(n, 1);
    f.ins().ireduce(I32, id)
}

pub(super) fn decode(f: &mut FunctionBuilder, id: Value) -> Value {
    let index = f.ins().iadd_imm(id, -1);
    f.ins().ishl_imm(index, 3)
}

pub(super) fn start_bit(f: &mut FunctionBuilder, out: &Output, id: Value) -> (Value, Value) {
    let base = f.ins().load(
        I64,
        MemFlagsData::trusted().with_readonly().with_can_move(),
        out.table,
        offset_of!(Runtime, starts) as i32,
    );
    let wide = f.ins().uextend(I64, id);
    let index = f.ins().ushr_imm(wide, 6);
    let offset = f.ins().ishl_imm(index, 3);
    let ptr = f.ins().iadd(base, offset);
    let one = f.ins().iconst(I64, 1);
    let mask = f.ins().ishl(one, id);
    (ptr, mask)
}

pub(super) fn publish(f: &mut FunctionBuilder, out: &Output, id: Value) {
    let (ptr, mask) = start_bit(f, out, id);
    f.ins().atomic_rmw(
        I64,
        MemFlagsData::new(),
        cranelift_codegen::ir::AtomicRmwOp::Or,
        ptr,
        mask,
    );
}

pub(super) fn array_size(f: &mut FunctionBuilder, len: Value, width: u32) -> Value {
    // 无符号扩展使负长度必定超过 TLAB。64 位计算避免长度乘宽度回绕。
    let units = f.ins().uextend(I64, len);
    let bytes = f.ins().ishl_imm(units, width.trailing_zeros() as i64);
    let size = f.ins().iadd_imm(bytes, i64::from(ARRAY_HEADER_SIZE) + 7);
    f.ins().band_imm(size, -8)
}

pub(super) fn reserve(f: &mut FunctionBuilder, out: &Output, bytes: Value, slow: Block) -> Value {
    debug_assert!(!out.concurrent_gc);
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
    let cursor = f
        .ins()
        .load(I64, flags, base, offset_of!(Tlab, cursor) as i32);
    let end = f.ins().load(I64, flags, base, offset_of!(Tlab, end) as i32);
    let next = f.ins().iadd(cursor, bytes);
    let fits = f.ins().icmp(IntCC::UnsignedLessThanOrEqual, next, end);
    heap::check(f, fits, slow);
    f.ins()
        .store(flags, next, base, offset_of!(Tlab, cursor) as i32);
    cursor
}

// long[] 和 double[] 在分配时还要登记 64 位槽。并发收集器必须通知标记器。
pub(super) fn array(
    f: &mut FunctionBuilder,
    out: &Output,
    op: &Operation,
    len: Value,
) -> Option<Block> {
    if !out.optimized || out.concurrent_gc {
        return None;
    }
    let (tag, width) = match *op {
        Operation::BasicArray(atype) if primitive_width(atype) < 8 => {
            (u32::from(atype), primitive_width(atype))
        }
        Operation::ReferenceArray {
            class,
            rank: 1,
            atype: 12,
        } => (reference_array_tag(class), 4),
        _ => return None,
    };
    let slow = f.create_block();
    f.set_cold_block(slow);
    let done = f.create_block();
    f.append_block_param(done, I32);
    let size = array_size(f, len, width);
    let cursor = reserve(f, out, size, slow);
    let id = encode(f, cursor);
    let ptr = out.address(f, cursor);
    let header = f.ins().iconst(I32, i64::from(tag));
    f.ins().store(MemFlagsData::new(), header, ptr, 0);
    f.ins().store(MemFlagsData::new(), len, ptr, 4);
    publish(f, out, id);
    f.ins().jump(done, &[id.into()]);
    f.switch_to_block(slow);
    Some(done)
}
