//! Unsafe 的对象偏移是运行时值。先验证实际布局，再生成单次原子访问。
//! 任何回退都发生在提交写入之前，CAS 比较失败直接返回 false。
use super::*;
use crate::runtime::heap::{ARRAY_HEADER_SIZE, OBJECT_HEADER_SIZE, SHAPE_MASK};

pub(in crate::jit::compiler) struct Write<'a> {
    object: Value,
    offset: Value,
    expected: Option<Value>,
    new: Reg,
    name: &'a str,
}

impl<'a> Write<'a> {
    pub(in crate::jit::compiler) fn new(
        object: Value,
        offset: Value,
        values: &[Reg],
        name: &'a str,
    ) -> Option<Self> {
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
    // 与 native_unsafe::array_slot 一致。数组使用完整 64 位偏移，静态标记只适用于 Class 对象。
    fn reference_slot(
        &self,
        f: &mut Function,
        ptr: Value,
        tag: Value,
        offset: Value,
        fail: Block,
    ) -> (Value, Value) {
        let refs = heap::reference_array(f, tag);
        heap::check(f, refs, fail);
        let len = f.load(I32, Memory::Plain, ptr, 4);
        Self::slot(f, ptr, len, offset)
    }

    fn slot(f: &mut Function, ptr: Value, len: Value, offset: Value) -> (Value, Value) {
        let flags = f.band_imm(offset, 3);
        let aligned = f.icmp_imm(IntCC::Equal, flags, 0);
        let bytes = f.iadd_imm(offset, -i64::from(ARRAY_HEADER_SIZE));
        let len = f.uextend(I64, len);
        let limit = f.ishl_imm(len, 2);
        let inside = f.icmp(IntCC::UnsignedLessThan, bytes, limit);
        let valid = f.band(aligned, inside);
        (f.iadd(ptr, offset), valid)
    }

    pub(in crate::jit::compiler) fn read_reference(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        array: Value,
        offset: Value,
    ) -> Value {
        self.loops.mark_sync(f);
        if !self.optimized {
            f.store(offset, self.slots, 0);
            self.access(f, r, pc, Operation::ReadReference, array);
            return read(f, self.slots, 0, Ref).1;
        }
        if let Some((start, len)) =
            self.guarded_array(f, r, pc, array, heap::ArrayAccess::Reference)
        {
            let ptr = self.address(f, start);
            let (slot, valid) = Self::slot(f, ptr, len, offset);
            self.guard(f, valid, r, pc);
            return f.atomic_load(I32, slot);
        }
        let fail = f.create_block();
        let ptr = self.pointer(f, array, fail);
        let tag = f.load(I32, Memory::Plain, ptr, 0);
        let (slot, valid) = self.reference_slot(f, ptr, tag, offset, fail);
        self.checked(f, valid, fail, r, pc);
        f.atomic_load(I32, slot)
    }

    fn cached_field(
        f: &mut Function,
        ptr: Value,
        tag: Value,
        offset: Value,
        cache: &std::sync::atomic::AtomicU64,
        slow: Block,
    ) -> Value {
        // 先排除静态、负数及高位溢出偏移，确保拼出的键不会与另一个类冲突。
        // 起始位已经以 acquire 读取。缓存精确匹配对象头和偏移才允许跳过字段表。
        let in_range = f.icmp_imm(IntCC::UnsignedLessThanOrEqual, offset, i32::MAX as i64);
        let high = f.uextend(I64, tag);
        let high = f.ishl_imm(high, 32);
        let key = f.bor(high, offset);
        let address = f.iconst(I64, std::ptr::from_ref(cache) as i64);
        let last = f.atomic_load(I64, address);
        let same = f.icmp(IntCC::Equal, key, last);
        let hit = f.band(in_range, same);
        heap::check(f, hit, slow);
        let base = f.iadd_imm(ptr, i64::from(OBJECT_HEADER_SIZE));
        f.iadd(base, offset)
    }

    pub(in crate::jit::compiler) fn read_integer(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        object: Value,
        offset: Value,
        kind: Kind,
    ) -> Reg {
        self.loops.mark_sync(f);
        self.scalars.forget(f);
        let field = self
            .optimized
            .then(|| Box::new(std::sync::atomic::AtomicU64::new(u64::MAX)));
        let join = field.as_ref().map(|cache| {
            let slow = f.create_block();
            let done = f.create_block();
            f.append_block_param(done, kind.ty());
            let ptr = self.pointer(f, object, slow);
            let tag = f.load(I32, Memory::Plain, ptr, 0);
            let slot = Self::cached_field(f, ptr, tag, offset, cache, slow);
            let value = f.atomic_load(kind.ty(), slot);
            f.jump(done, &[value]);
            f.switch_to_block(slow);
            done
        });
        f.store(offset, self.slots, 0);
        self.access(f, r, pc, Operation::ReadInteger { kind, field }, object);
        let value = read(f, self.slots, 0, kind);
        if let Some(done) = join {
            f.jump(done, &[value.1]);
            f.switch_to_block(done);
            return Reg(kind, f.block_params(done)[0]);
        }
        value
    }

    pub(in crate::jit::compiler) fn atomic_write(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        op: Write<'_>,
    ) -> Option<Value> {
        self.loops.mark_sync(f);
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
        let field = self
            .optimized
            .then(|| Box::new(std::sync::atomic::AtomicU64::new(u64::MAX)));
        if let Some(cache) = &field {
            let slow = f.create_block();
            let done = f.create_block();
            if cas {
                f.append_block_param(done, I32);
            }
            if new.0 == Ref {
                self.require_no_marking(f, slow);
            }
            let ptr = self.pointer(f, object, slow);
            let tag = f.load(I32, Memory::Plain, ptr, 0);
            let commit = f.create_block();
            f.append_block_param(commit, I64);
            if new.0 == Ref {
                let instance = f.create_block();
                let array = f.create_block();
                let shape = f.band_imm(tag, i64::from(SHAPE_MASK));
                f.brif(shape, array, &[], instance, &[]);
                f.switch_to_block(array);
                let (slot, valid) = self.reference_slot(f, ptr, tag, offset, slow);
                heap::check(f, valid, slow);
                self.check_reference_store(f, r, pc, object, tag, new.1);
                f.jump(commit, &[slot]);
                f.switch_to_block(instance);
            }

            let field_ptr = Self::cached_field(f, ptr, tag, offset, cache, slow);
            f.jump(commit, &[field_ptr]);
            f.switch_to_block(commit);
            let slot = f.block_params(commit)[0];
            if let Some(old) = expected {
                let actual = f.atomic_cas(slot, old, new.1);
                let ok = f.icmp(IntCC::Equal, actual, old);
                let result = f.uextend(I32, ok);
                f.jump(done, &[result]);
            } else {
                f.atomic_store(new.1, slot);
                f.jump(done, &[]);
            }
            f.switch_to_block(slow);
            join = Some(done);
        }
        f.store(offset, self.slots, 0);
        if let Some(old) = expected {
            let v = bits(f, Reg(new.0, old));
            f.store(v, self.slots, 8);
        }
        let v = bits(f, new);
        f.store(v, self.slots, if cas { 16 } else { 8 });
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
                f.jump(done, &[v]);
            } else {
                f.jump(done, &[]);
            }
            f.switch_to_block(done);
            return cas.then(|| f.block_params(done)[0]);
        }
        result
    }

    // 与 Threads 的轻量监视器共用同一个原子字。竞争、重入以及需要
    // 并发 GC 标记的入口仍由运行时处理。成功 CAS 后不能重放指令。
    pub(in crate::jit::compiler) fn monitor(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        id: Value,
        enter: bool,
    ) {
        use crate::jit::runtime::Runtime;
        use std::mem::offset_of;
        self.loops.mark_sync(f);
        if !self.optimized {
            self.access(f, r, pc, Operation::Monitor { enter }, id);
            return;
        }
        self.scalars.forget(f);
        let slow = f.create_block();
        let done = f.create_block();
        let thread = f.load(
            I32,
            Memory::Plain,
            self.table,
            offset_of!(Runtime, thread_object) as i32,
        );
        if enter {
            self.require_no_marking(f, slow);
        }
        heap::check(f, id, slow);
        heap::check(f, thread, slow);
        let slot = f.load(
            I64,
            Memory::ReadOnly,
            self.table,
            offset_of!(Runtime, monitor) as i32,
        );
        let high = f.uextend(I64, thread);
        let high = f.ishl_imm(high, 32);
        let low = f.uextend(I64, id);
        let key = f.bor(high, low);
        let empty = f.iconst(I64, 0);
        let (from, to) = if enter { (empty, key) } else { (key, empty) };
        let old = f.atomic_cas(slot, from, to);
        let hit = f.icmp(IntCC::Equal, old, from);
        f.brif(hit, done, &[], slow, &[]);
        f.switch_to_block(slow);
        f.set_cold_block(slow);
        self.access(f, r, pc, Operation::Monitor { enter }, id);
        f.jump(done, &[]);
        f.switch_to_block(done);
    }
}
