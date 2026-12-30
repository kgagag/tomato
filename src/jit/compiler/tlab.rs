//! 在本线程已经清零的分配区内移动游标。对象头初始化后才发布起始位。
use super::*;
use crate::jit::runtime::Runtime;
use crate::runtime::heap::{
    instance_bytes, primitive_width, reference_array_tag, Tlab, ARRAY_HEADER_SIZE, CLASS_SHIFT,
};
use std::mem::offset_of;

pub(super) fn encode(f: &mut Function, pos: Value) -> Value {
    let n = f.ushr_imm(pos, 3);
    let id = f.iadd_imm(n, 1);
    f.ireduce(I32, id)
}

pub(super) fn decode(f: &mut Function, id: Value) -> Value {
    // 相对于 heap_base - 8 的字节偏移。把减一移到基址，循环中只需一条带缩放的 add。
    let index = if f.value_type(id) == I32 {
        f.uextend(I64, id)
    } else {
        id
    };
    f.ishl_imm(index, 3)
}

pub(super) fn start_word(f: &mut Function, out: &Output, id: Value) -> Value {
    let base = f.load(
        I64,
        Memory::ReadOnly,
        out.table,
        offset_of!(Runtime, starts) as i32,
    );
    let word = f.ushr_imm(id, 6);
    let index = f.uextend(I64, word);
    let offset = f.ishl_imm(index, 3);
    f.iadd(base, offset)
}

pub(super) fn start_bit(f: &mut Function, out: &Output, id: Value) -> (Value, Value) {
    let ptr = start_word(f, out, id);
    let one = f.iconst(I64, 1);
    let mask = f.ishl(one, id);
    (ptr, mask)
}

// 新对象仍在本线程的分配区。标记器先登记，其他线程随后才能看到起始位。
pub(super) fn register(f: &mut Function, out: &Output, first: Value, stride: Value, count: u32) {
    if let Some(barrier) = out.marking_branch(f) {
        let done = f.create_block();
        f.jump(done, &[]);
        f.switch_to_block(barrier);
        let addr = f.iconst(I64, crate::jit::runtime::register_new as *const () as i64);
        let count = f.iconst(I32, i64::from(count));
        f.indirect(addr, &[out.heap, first, stride, count], &[]);
        f.jump(done, &[]);
        f.switch_to_block(done);
    }
}

pub(super) fn publish(f: &mut Function, out: &Output, id: Value) {
    let zero = f.iconst(I32, 0);
    register(f, out, id, zero, 1);
    publish_bit(f, out, id);
}

pub(super) fn publish_pair(f: &mut Function, out: &Output, first: Value, second: Value) {
    let stride = f.isub(second, first);
    register(f, out, first, stride, 2);
    publish_bit(f, out, first);
    publish_bit(f, out, second);
}

fn publish_bit(f: &mut Function, out: &Output, id: Value) {
    let (ptr, mask) = start_bit(f, out, id);
    f.atomic_or(ptr, mask);
}

pub(super) fn array_size(f: &mut Function, len: Value, width: u32) -> Value {
    // 无符号扩展使负长度必定超过 TLAB。64 位计算避免长度乘宽度回绕。
    let units = f.uextend(I64, len);
    let bytes = f.ishl_imm(units, width.trailing_zeros() as i64);
    let size = f.iadd_imm(bytes, i64::from(ARRAY_HEADER_SIZE) + 7);
    f.band_imm(size, -8)
}

pub(super) fn reserve(f: &mut Function, out: &Output, bytes: Value, slow: Block) -> Value {
    let base = f.iadd_imm(out.heap, offset_of!(Heap, local) as i64);
    let epoch = f.load(I64, Memory::Plain, base, offset_of!(Tlab, epoch) as i32);
    let current = f.load(
        I64,
        Memory::ReadOnly,
        out.table,
        offset_of!(Runtime, epoch) as i32,
    );
    let valid = f.icmp(IntCC::Equal, epoch, current);
    heap::check(f, valid, slow);
    let cursor = f.load(I64, Memory::Plain, base, offset_of!(Tlab, cursor) as i32);
    let end = f.load(I64, Memory::Plain, base, offset_of!(Tlab, end) as i32);
    let next = f.iadd(cursor, bytes);
    let fits = f.icmp(IntCC::UnsignedLessThanOrEqual, next, end);
    heap::check(f, fits, slow);
    f.store(next, base, offset_of!(Tlab, cursor) as i32);
    cursor
}

pub(super) fn reserve_instance(
    f: &mut Function,
    out: &Output,
    class: &Class,
    slow: Block,
) -> Value {
    // RuntimeAccess::execute 本身占一层。更深的嵌套调用还要登记临时根。
    let depth = offset_of!(Heap, roots.depth);
    let nested = f.load(I64, Memory::Plain, out.heap, depth as i32);
    let normal = f.icmp_imm(IntCC::UnsignedLessThanOrEqual, nested, 1);
    heap::check(f, normal, slow);
    let size = f.iconst(I64, i64::from(instance_bytes(class)));
    reserve(f, out, size, slow)
}

// 保留通向原分配函数的边，逃逸分析消除对象时可以跳过整个快速路径。
pub(super) fn instance(
    f: &mut Function,
    out: &Output,
    class: &Class,
) -> Option<(Inst, Block, Block)> {
    if !out.optimize_loop || !class.wide_offsets.is_empty() || class.has_finalizer {
        return None;
    }
    let fast = f.create_block();
    let slow = f.create_block();
    let done = f.create_block();
    f.set_cold_block(slow);
    f.append_block_param(done, I64);
    let enter = f.jump(fast, &[]);
    f.switch_to_block(fast);
    let cursor = reserve_instance(f, out, class, slow);
    let id = encode(f, cursor);
    let ptr = out.tlab_address(f, cursor);
    let tag = f.iconst(I32, (class.id << CLASS_SHIFT) as i64);
    f.store(tag, ptr, 0);
    publish(f, out, id);
    let reference = f.uextend(I64, id);
    f.jump(done, &[reference]);
    f.switch_to_block(slow);
    Some((enter, slow, done))
}

// long[] 和 double[] 在分配时还要登记 64 位槽。
pub(super) fn array(f: &mut Function, out: &Output, op: &Operation, len: Value) -> Option<Block> {
    if !out.optimized {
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
    let ptr = out.tlab_address(f, cursor);
    let header = f.iconst(I32, i64::from(tag));
    f.store(header, ptr, 0);
    f.store(len, ptr, 4);
    publish(f, out, id);
    f.jump(done, &[id]);
    f.switch_to_block(slow);
    Some(done)
}
