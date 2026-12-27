//! Unsafe 的对象偏移是运行时值。先验证实际布局，再生成单次原子访问。
//! 任何回退都发生在提交写入之前，CAS 比较失败直接返回 false。
use super::*;
use crate::runtime::heap::{ARRAY_HEADER_SIZE, OBJECT_HEADER_SIZE, SHAPE_MASK};

pub(super) struct Write<'a> {
    object: Value,
    offset: Value,
    expected: Option<Value>,
    new: Reg,
    name: &'a str,
}

impl<'a> Write<'a> {
    pub(super) fn new(object: Value, offset: Value, values: &[Reg], name: &'a str) -> Option<Self> {
        let (expected, new) = match values {
            [new] => (None, *new),
            [old, new] if old.0 == new.0 => (Some(old.1), *new),
            _ => return None,
        };
        Some(Self {
            object,
            offset,
            expected,
            new,
            name,
        })
    }
}

impl Output<'_> {
    // 与 native_unsafe::array_slot 一致。偏移高位不能截断，bit 31 保留给静态字段。
    fn reference_slot(
        &self,
        f: &mut FunctionBuilder,
        ptr: Value,
        tag: Value,
        offset: Value,
        fail: Block,
    ) -> (Value, Value) {
        let refs = heap::reference_array(f, tag);
        heap::check(f, refs, fail);
        let len = f.ins().load(I32, MemFlagsData::new(), ptr, 4);
        Self::slot(f, ptr, len, offset)
    }

    fn slot(f: &mut FunctionBuilder, ptr: Value, len: Value, offset: Value) -> (Value, Value) {
        let flags = f.ins().band_imm(offset, !0x7fff_fffc_i64);
        let aligned = f.ins().icmp_imm(IntCC::Equal, flags, 0);
        let bytes = f.ins().iadd_imm(offset, -i64::from(ARRAY_HEADER_SIZE));
        let len = f.ins().uextend(I64, len);
        let limit = f.ins().ishl_imm(len, 2);
        let inside = f.ins().icmp(IntCC::UnsignedLessThan, bytes, limit);
        let valid = f.ins().band(aligned, inside);
        (f.ins().iadd(ptr, offset), valid)
    }

    pub(super) fn read_reference(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        array: Value,
        offset: Value,
    ) -> Value {
        self.loops.has_volatile = true;
        if !self.optimized || self.concurrent_gc {
            f.ins().store(MemFlagsData::new(), offset, self.slots, 0);
            self.access(f, r, pc, Operation::ReadReference, array);
            return read(f, self.slots, 0, Ref).1;
        }
        if let Some((start, len)) =
            self.guarded_array(f, r, pc, array, heap::ArrayAccess::Reference)
        {
            let ptr = self.address(f, start);
            let (slot, valid) = Self::slot(f, ptr, len, offset);
            self.guard(f, valid, r, pc);
            return f.ins().atomic_load(I32, MemFlagsData::new(), slot);
        }
        let fail = f.create_block();
        let ptr = self.pointer(f, array, fail);
        let tag = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
        let (slot, valid) = self.reference_slot(f, ptr, tag, offset, fail);
        self.checked(f, valid, fail, r, pc);
        f.ins().atomic_load(I32, MemFlagsData::new(), slot)
    }

    pub(super) fn atomic_write(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        op: Write<'_>,
    ) -> Option<Value> {
        self.loops.has_volatile = true;
        self.scalars.forget(f);
        let Write {
            object,
            offset,
            expected,
            new,
            name,
        } = op;
        let cas = expected.is_some();
        let mut join = None;
        let field = (self.optimized && !self.concurrent_gc)
            .then(|| Box::new(std::sync::atomic::AtomicU64::new(u64::MAX)));
        if let Some(cache) = &field {
            let slow = f.create_block();
            let done = f.create_block();
            if cas {
                f.append_block_param(done, I32);
            }
            let ptr = self.pointer(f, object, slow);
            let tag = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
            let commit = f.create_block();
            f.append_block_param(commit, I64);
            if new.0 == Ref {
                let instance = f.create_block();
                let array = f.create_block();
                let shape = f.ins().band_imm(tag, i64::from(SHAPE_MASK));
                f.ins().brif(shape, array, &[], instance, &[]);
                f.switch_to_block(array);
                let (slot, valid) = self.reference_slot(f, ptr, tag, offset, slow);
                heap::check(f, valid, slow);
                self.check_reference_store(f, r, pc, object, tag, new.1);
                f.ins().jump(commit, &[slot.into()]);
                f.switch_to_block(instance);
            }

            // 先排除静态、负数及高位溢出偏移，确保拼出的键不会与另一个类冲突。
            // 地址表已经以 acquire 读取。缓存精确匹配对象头和偏移才允许跳过字段表。
            let in_range =
                f.ins()
                    .icmp_imm(IntCC::UnsignedLessThanOrEqual, offset, i32::MAX as i64);
            let high = f.ins().uextend(I64, tag);
            let high = f.ins().ishl_imm(high, 32);
            let key = f.ins().bor(high, offset);
            let address = f
                .ins()
                .iconst(I64, std::ptr::from_ref(cache.as_ref()) as i64);
            let last = f.ins().atomic_load(I64, MemFlagsData::new(), address);
            let same = f.ins().icmp(IntCC::Equal, key, last);
            let hit = f.ins().band(in_range, same);
            heap::check(f, hit, slow);
            let base = f.ins().iadd_imm(ptr, i64::from(OBJECT_HEADER_SIZE));
            let field_ptr = f.ins().iadd(base, offset);
            f.ins().jump(commit, &[field_ptr.into()]);
            f.switch_to_block(commit);
            let slot = f.block_params(commit)[0];
            if let Some(old) = expected {
                let actual = f.ins().atomic_cas(MemFlagsData::new(), slot, old, new.1);
                let ok = f.ins().icmp(IntCC::Equal, actual, old);
                let result = f.ins().uextend(I32, ok);
                f.ins().jump(done, &[result.into()]);
            } else {
                f.ins().atomic_store(MemFlagsData::new(), new.1, slot);
                f.ins().jump(done, &[]);
            }
            f.switch_to_block(slow);
            join = Some(done);
        }
        f.ins().store(MemFlagsData::new(), offset, self.slots, 0);
        if let Some(old) = expected {
            let v = bits(f, Reg(new.0, old));
            f.ins().store(MemFlagsData::new(), v, self.slots, 8);
        }
        let v = bits(f, new);
        f.ins()
            .store(MemFlagsData::new(), v, self.slots, if cas { 16 } else { 8 });
        self.access(
            f,
            r,
            pc,
            Operation::AtomicWrite {
                name: name.into(),
                kind: new.0,
                cas,
                field,
            },
            object,
        );
        let result = cas.then(|| read(f, self.slots, 0, Int).1);
        if let Some(done) = join {
            if let Some(v) = result {
                f.ins().jump(done, &[v.into()]);
            } else {
                f.ins().jump(done, &[]);
            }
            f.switch_to_block(done);
            return cas.then(|| f.block_params(done)[0]);
        }
        result
    }

    // 与 Threads 的轻量监视器共用同一个原子字。竞争、重入以及需要
    // 并发 GC 标记的入口仍由运行时处理。成功 CAS 后不能重放指令。
    pub(super) fn monitor(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        id: Value,
        enter: bool,
    ) {
        use crate::jit::runtime::Runtime;
        use std::mem::offset_of;
        self.loops.has_volatile = true;
        if !self.optimized || self.concurrent_gc {
            self.access(f, r, pc, Operation::Monitor { enter }, id);
            return;
        }
        self.scalars.forget(f);
        let slow = f.create_block();
        let done = f.create_block();
        let thread = f.ins().load(
            I32,
            MemFlagsData::new(),
            self.table,
            offset_of!(Runtime, thread_object) as i32,
        );
        heap::check(f, id, slow);
        heap::check(f, thread, slow);
        let slot = f.ins().load(
            I64,
            MemFlagsData::trusted().with_readonly().with_can_move(),
            self.table,
            offset_of!(Runtime, monitor) as i32,
        );
        let high = f.ins().uextend(I64, thread);
        let high = f.ins().ishl_imm(high, 32);
        let low = f.ins().uextend(I64, id);
        let key = f.ins().bor(high, low);
        let empty = f.ins().iconst(I64, 0);
        let (from, to) = if enter { (empty, key) } else { (key, empty) };
        let old = f.ins().atomic_cas(MemFlagsData::new(), slot, from, to);
        let hit = f.ins().icmp(IntCC::Equal, old, from);
        f.ins().brif(hit, done, &[], slow, &[]);
        f.switch_to_block(slow);
        f.set_cold_block(slow);
        self.access(f, r, pc, Operation::Monitor { enter }, id);
        f.ins().jump(done, &[]);
        f.switch_to_block(done);
    }
}
