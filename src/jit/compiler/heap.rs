//! 生成堆访问指令。引用仍是对象编号，只有在执行机器码时才换算成地址。
use super::*;
use crate::common::param::DataType;
use crate::jit::runtime::Runtime;
use crate::runtime::heap::{
    ARRAY_HEADER_SIZE, CLASS_SHIFT, OBJECT_HEADER_SIZE, PAGE_SHIFT, PAGE_SIZE, PRESENT, SHAPE_MASK,
};
use cranelift_codegen::ir::Type;
use std::mem::offset_of;

// 与 Heap::read/write 一样按字段宽度访问，窄字段更新保留同一字中的其它字段。
fn word(f: &mut FunctionBuilder, ptr: Value, offset: i32) -> (Value, Value) {
    let addr = f.ins().iadd_imm(ptr, i64::from(offset));
    let base = f.ins().band_imm(addr, -4);
    let byte = f.ins().band_imm(addr, 3);
    let shift = f.ins().ishl_imm(byte, 3);
    (base, f.ins().ireduce(I32, shift))
}

// 对象头只占 4 字节，旁边可能是被其它线程修改的字段，不能合成 64 位读。
fn object_header(f: &mut FunctionBuilder, ptr: Value) -> (Value, Value) {
    let tag = load(f, ptr, 0, I32);
    let shape = f.ins().band_imm(tag, i64::from(SHAPE_MASK));
    let object = f.ins().icmp_imm(IntCC::Equal, shape, 0);
    let class = f.ins().ushr_imm(tag, CLASS_SHIFT as i64);
    (object, class)
}

fn array_header(f: &mut FunctionBuilder, ptr: Value) -> (Value, Value) {
    (load(f, ptr, 0, I32), load(f, ptr, 4, I32))
}

fn load(f: &mut FunctionBuilder, ptr: Value, offset: i32, ty: Type) -> Value {
    if ty == I32 || ty == I64 {
        let addr = f.ins().iadd_imm(ptr, i64::from(offset));
        return f.ins().atomic_load(ty, MemFlagsData::new(), addr);
    }
    let (base, shift) = word(f, ptr, offset);
    let bits = f.ins().atomic_load(I32, MemFlagsData::new(), base);
    let value = f.ins().ushr(bits, shift);
    f.ins().ireduce(ty, value)
}

fn store(f: &mut FunctionBuilder, ptr: Value, offset: i32, ty: Type, Reg(k, v): Reg) {
    let raw = match k {
        Float | Double => f.ins().bitcast(ty, MemFlagsData::new(), v),
        Int if ty != I32 => f.ins().ireduce(ty, v),
        _ => v,
    };
    let flags = MemFlagsData::new();
    if ty == I32 || ty == I64 {
        let base = f.ins().iadd_imm(ptr, i64::from(offset));
        f.ins().atomic_store(flags, raw, base);
        return;
    }
    let (base, shift) = word(f, ptr, offset);
    let raw = f.ins().uextend(I32, raw);
    let value = f.ins().ishl(raw, shift);
    let mask = f.ins().iconst(I32, (1i64 << ty.bits()) - 1);
    let mask = f.ins().ishl(mask, shift);
    let retry = f.create_block();
    let done = f.create_block();
    f.ins().jump(retry, &[]);
    f.switch_to_block(retry);
    let old = f.ins().atomic_load(I32, flags, base);
    let keep = f.ins().band_not(old, mask);
    let new = f.ins().bor(keep, value);
    let seen = f.ins().atomic_cas(flags, base, old, new);
    let success = f.ins().icmp(IntCC::Equal, seen, old);
    f.ins().brif(success, done, &[], retry, &[]);
    f.switch_to_block(done);
}

fn widen(f: &mut FunctionBuilder, raw: Value, k: Kind, ty: Type, signed: bool) -> Reg {
    Reg(
        k,
        match k {
            Float | Double => f.ins().bitcast(k.ty(), MemFlagsData::new(), raw),
            Int if ty != I32 && signed => f.ins().sextend(I32, raw),
            Int if ty != I32 => f.ins().uextend(I32, raw),
            _ => raw,
        },
    )
}

// 同一条字节码的所有检查共用一个回退点，失败时还原到本条指令之前。
fn check(f: &mut FunctionBuilder, ok: Value, fail: Block) {
    let next = f.create_block();
    f.ins().brif(ok, next, &[], fail, &[]);
    f.switch_to_block(next);
}

// 只能复用同一基本块内完全相同的数组、下标和元素类型。数组内容仍逐次读取。
#[derive(Clone, Copy)]
pub(super) struct ArrayCheck {
    block: Block,
    id: Value,
    index: Value,
    op: u8,
    start: Value,
    tag: Value,
    boolean: Option<Value>,
}

// Object[] 也能接收 String[] 和 int[][]，它们的元素都是引用。
fn reference_array(f: &mut FunctionBuilder, tag: Value) -> Value {
    let shape = f.ins().band_imm(tag, i64::from(SHAPE_MASK));
    let refs = f
        .ins()
        .icmp_imm(IntCC::UnsignedGreaterThanOrEqual, shape, 12 << 8);
    let depth = f.ins().ireduce(I8, tag);
    let multi = f.ins().icmp_imm(IntCC::UnsignedGreaterThan, depth, 1);
    f.ins().bor(refs, multi)
}

fn primitive_array(f: &mut FunctionBuilder, tag: Value, atype: u8) -> Value {
    f.ins()
        .icmp_imm(IntCC::Equal, tag, (i64::from(atype) << 8) | 1)
}

// 只复用同一基本块内、已验证的对象地址。
#[derive(Clone, Copy)]
pub(super) struct FieldCheck {
    block: Block,
    id: Value,
    owner: usize,
    ptr: Value,
}

#[derive(Clone, Copy)]
pub(super) struct ArrayHeader {
    start: Value,
    tag: Value,
    length: Value,
    min_length: i32,
}

impl ArrayHeader {
    // 只认实际下标寄存器的常量定义，跳转合并的变量仍按动态下标处理。
    fn covers(&self, f: &FunctionBuilder, index: Value) -> bool {
        use cranelift_codegen::ir::{InstructionData, Opcode, ValueDef};
        let ValueDef::Result(inst, _) = f.func.dfg.value_def(index) else {
            return false;
        };
        matches!(f.func.dfg.insts[inst], InstructionData::UnaryImm {
            opcode: Opcode::Iconst, imm, ..
        } if (0..i64::from(self.min_length)).contains(&imm.bits()))
    }
}

impl Output<'_> {
    // 第一个循环只有一个入口，且循环内没有可以重新进入机器码的调用点。
    // 只提前读不可变的数组头。空引用等情况从循环头解释，零次循环也不会提前抛错。
    pub(super) fn hoist_arrays(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        code: &[Instruction],
        written: &[Option<usize>],
        fixed: &mut Vec<(usize, Reg)>,
    ) {
        // 同一数组取多个常量下标时，按最大的下标检查一次长度。
        let mut lengths = vec![None; r.locals.len()];
        for (pos, ins) in code.iter().enumerate() {
            if !matches!(ins.op, 0x19 | 0x2a..=0x2d) {
                continue;
            }
            let (_, slot) = local_slot(ins);
            if written
                .get(slot)
                .is_none_or(|last| last.is_some_and(|pc| pc >= code[0].pc))
            {
                continue;
            }
            let required = match &code[pos + 1..] {
                [first, ..] if first.op == 0xbe => 0,
                [index, load, ..] if matches!(load.op, 0x2e..=0x35) => match index.op {
                    0x03..=0x08 => i32::from(index.op) - 2,
                    0x10 | 0x11 if index.arg >= 0 => index.arg + 1,
                    0x15 | 0x1a..=0x1d => 0,
                    _ => continue,
                },
                _ => continue,
            };
            lengths[slot] = lengths[slot].max(Some(required));
        }
        for (slot, length) in lengths.into_iter().enumerate() {
            let (Some(min_length), reg @ Reg(Ref, id)) = (length, r.locals[slot]) else {
                continue;
            };
            let fail = f.create_block();
            let start = self.offset(f, id, fail);
            let ptr = self.address(f, start);
            let (tag, length) = array_header(f, ptr);
            let shape = f.ins().band_imm(tag, i64::from(SHAPE_MASK));
            let mut ok = f.ins().icmp_imm(IntCC::NotEqual, shape, 0);
            if min_length > 0 {
                let fits = f.ins().icmp_imm(
                    IntCC::UnsignedGreaterThanOrEqual,
                    length,
                    i64::from(min_length),
                );
                ok = f.ins().band(ok, fits);
            }
            self.checked(f, ok, fail, r, code[0].pc);
            self.loop_arrays.insert(
                id,
                ArrayHeader {
                    start,
                    tag,
                    length,
                    min_length,
                },
            );
            fixed.push((slot, reg));
        }
    }

    pub(super) fn check_array_type(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        id: Value,
        atype: u8,
    ) {
        // null 可以作为参数、返回值或字段值。非空时只需核对数组头。
        let done = f.create_block();
        let non_null = f.create_block();
        let fail = f.create_block();
        f.ins().brif(id, non_null, &[], done, &[]);
        f.switch_to_block(non_null);
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let tag = load(f, ptr, 0, I32);
        let ok = if atype == 12 {
            reference_array(f, tag)
        } else {
            primitive_array(f, tag, atype)
        };
        self.checked(f, ok, fail, r, pc);
        f.ins().jump(done, &[]);
        f.switch_to_block(done);
    }

    // 每次 getstatic 都读取共享值，不能把可变字段提前到循环入口。
    fn static_field(
        &mut self,
        f: &mut FunctionBuilder,
        field: crate::jit::runtime::StaticField,
    ) -> Value {
        let ptr = self.operation(f, Operation::Static(field));
        abi::helper(
            f,
            crate::jit::runtime::read_static as *const () as usize,
            &[(I64, ptr)],
            I64,
        )
    }

    pub(super) fn checked(
        &mut self,
        f: &mut FunctionBuilder,
        ok: Value,
        fail: Block,
        r: &Registers,
        pc: usize,
    ) {
        let pass = f.create_block();
        f.ins().brif(ok, pass, &[], fail, &[]);
        f.switch_to_block(fail);
        f.set_cold_block(fail);
        self.spill(f, r, pc, ResumeKind::Guard);
        f.switch_to_block(pass);
    }

    fn offset(&self, f: &mut FunctionBuilder, id: Value, fail: Block) -> Value {
        let flags = MemFlagsData::new();
        let count = f
            .ins()
            .load(I64, flags, self.table, offset_of!(Runtime, count) as i32);
        let id = f.ins().uextend(I64, id);
        // 编号 0 永不分配，下面的表项存活检查同时处理 null。
        let valid = f.ins().icmp(IntCC::UnsignedLessThan, id, count);
        check(f, valid, fail);

        // 地址表按需分页。页指针发布之后不移动，GC 只更新页内的 32 位偏移。
        let map = f
            .ins()
            .load(I64, flags, self.table, offset_of!(Runtime, map) as i32);
        let page = f.ins().ushr_imm(id, i64::from(PAGE_SHIFT));
        let delta = f.ins().ishl_imm(page, 3);
        let ptr = f.ins().iadd(map, delta);
        let slots = f.ins().atomic_load(I64, flags, ptr);
        let allocated = f.ins().icmp_imm(IntCC::NotEqual, slots, 0);
        check(f, allocated, fail);
        let slot = f.ins().band_imm(id, (PAGE_SIZE - 1) as i64);
        let delta = f.ins().ishl_imm(slot, 2);
        let entry = f.ins().iadd(slots, delta);
        let bits = f.ins().atomic_load(I32, flags, entry);
        let live = f.ins().icmp_imm(IntCC::NotEqual, bits, 0);
        check(f, live, fail);
        let offset = f.ins().band_imm(bits, i64::from(!PRESENT));
        let offset = f.ins().uextend(I64, offset);
        // 跨块对象不能按连续地址做指针运算。回到当前指令，由运行时按段表访问。
        if self.concurrent_gc {
            let split = f
                .ins()
                .band_imm(offset, crate::memory::free_list::SPLIT as i64);
            let direct = f.ins().icmp_imm(IntCC::Equal, split, 0);
            check(f, direct, fail);
        }
        offset
    }

    fn address(&self, f: &mut FunctionBuilder, offset: Value) -> Value {
        let base = f.ins().load(
            I64,
            MemFlagsData::new(),
            self.table,
            offset_of!(Runtime, memory) as i32,
        );
        f.ins().iadd(base, offset)
    }

    // new 的类号和偏移已经确定。重入时 SSA 值会重新定义，不传播 GC 前的偏移。
    pub(super) fn new_instance(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        class: usize,
    ) -> Reg {
        let cid = f.ins().iconst(I64, class as i64);
        let pair = abi::helper(
            f,
            crate::jit::runtime::allocate as *const () as usize,
            &[(I64, self.heap), (I64, self.table), (I64, cid)],
            I64,
        );
        let id = f.ins().ireduce(I32, pair);
        self.guard(f, id, r, pc);
        let offset = f.ins().ushr_imm(pair, 32);
        let call = f.func.dfg.value_def(pair).inst().unwrap();
        self.fresh.insert(
            id,
            objects::Allocation {
                receiver: Receiver {
                    id,
                    offset,
                    class: class as u32,
                },
                call,
                fields: vec![],
            },
        );
        if self.optimize_loop {
            self.scalars.start(f, &self.classes[class], id);
        }
        Reg(Ref, id)
    }

    // 只内联最近一次普通实例检查通过的情况。类号、版本或形状变化仍查运行时。
    pub(super) fn type_guard(&mut self, f: &mut FunctionBuilder, id: Value, last: usize) -> Block {
        let done = f.create_block();
        let slow = f.create_block();
        let nonnull = f.create_block();
        f.ins().brif(id, nonnull, &[], done, &[]);
        f.switch_to_block(nonnull);
        let start = self.offset(f, id, slow);
        let ptr = self.address(f, start);
        let (object, class) = object_header(f, ptr);
        let flags = MemFlagsData::new();
        let versions = f.ins().load(
            I64,
            flags,
            self.table,
            offset_of!(Runtime, definitions) as i32,
        );
        let version = f.ins().atomic_load(I64, flags, versions);
        self.guards.versions.push(version);
        let high = f.ins().ishl_imm(version, 32);
        let low = f.ins().ishl_imm(class, 1);
        let low = f.ins().iadd_imm(low, 3);
        let low = f.ins().uextend(I64, low);
        let key = f.ins().bor(high, low);
        let cell = f.ins().iconst(I64, last as i64);
        let value = f.ins().atomic_load(I64, flags, cell);
        let same = f.ins().icmp(IntCC::Equal, key, value);
        let pass = f.ins().band(object, same);
        f.ins().brif(pass, done, &[], slow, &[]);
        f.switch_to_block(slow);
        f.set_cold_block(slow);
        done
    }

    pub(super) fn receiver(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        id: Value,
        class: u32,
        alternate: Option<Block>,
    ) -> Receiver {
        if alternate.is_none() {
            if let Some(this) = self.known_receiver(id).filter(|this| this.class == class) {
                return this;
            }
        }
        if let Some((block, this)) = self.last_cast {
            if Some(block) == f.current_block() && this.id == id && this.class == class {
                let exact = f
                    .ins()
                    .icmp_imm(IntCC::NotEqual, this.offset, UNKNOWN_OFFSET);
                if let Some(fail) = alternate {
                    check(f, exact, fail);
                } else {
                    self.guard(f, exact, r, pc);
                }
                return this;
            }
        }
        let cached = self.guards.offset(f, id);
        let fail = alternate.unwrap_or_else(|| f.create_block());
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let raw = load(f, ptr, 0, I32);
        let expected = i64::from(class) << CLASS_SHIFT;
        let ok = f.ins().icmp_imm(IntCC::Equal, raw, expected);
        if alternate.is_some() {
            check(f, ok, fail);
        } else {
            self.checked(f, ok, fail, r, pc);
        }
        Receiver {
            id,
            class,
            offset: cached.map_or(start, |site| site.remember(f, id, start)),
        }
    }

    fn field_address(
        &mut self,
        f: &mut FunctionBuilder,
        before: &Registers,
        pc: usize,
        id: Value,
        owner: usize,
    ) -> Value {
        if let Some(last) = self.last_field {
            if Some(last.block) == f.current_block() && last.id == id && last.owner == owner {
                return last.ptr;
            }
        }
        if let Some(this) = self.known_receiver(id) {
            if self.inherits(this.class, owner) {
                return self.address(f, this.offset);
            }
        }
        let cached = self.guards.offset(f, id);
        let fail = f.create_block();
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let (object, actual) = object_header(f, ptr);
        self.checked(f, object, fail, before, pc);
        let same = f.ins().icmp_imm(IntCC::Equal, actual, owner as i64);
        // 同类直接访问。子类沿用元空间的继承关系检查，保留父类字段的偏移。
        let ready = f.create_block();
        let other = f.create_block();
        f.ins().brif(same, ready, &[], other, &[]);
        f.switch_to_block(other);
        self.access(f, before, pc, Operation::Subclass(owner), actual);
        f.ins().jump(ready, &[]);
        f.switch_to_block(ready);
        let ptr = if let Some(site) = cached {
            let offset = site.remember(f, id, start);
            self.address(f, offset)
        } else {
            ptr
        };
        if let Some(block) = f.current_block().filter(|_| self.optimized) {
            self.last_field = Some(FieldCheck {
                block,
                id,
                owner,
                ptr,
            });
        }
        ptr
    }

    pub(super) fn field(
        &mut self,
        f: &mut FunctionBuilder,
        r: &mut Registers,
        ins: &Instruction,
        field: Field,
        k: Kind,
    ) -> Option<()> {
        let (owner, offset, ty, instance_size, reference_write, final_ref, referent) = match field {
            Field::WriteStatic(field, desc, loader) => {
                let reg = *r.stack.last()?;
                if reg.0 != k {
                    return None;
                }
                let value = bits(f, reg);
                f.ins().store(MemFlagsData::new(), value, self.slots, 0);
                let zero = f.ins().iconst(I32, 0);
                self.access(
                    f,
                    r,
                    ins.pc,
                    Operation::WriteStatic(field, k, desc, loader),
                    zero,
                );
                r.stack.pop();
                return Some(());
            }
            Field::Static(field) => {
                let raw = self.static_field(f, field);
                r.stack.push(from_bits(f, raw, k));
                return Some(());
            }
            Field::Instance {
                owner,
                offset,
                ty,
                instance_size,
                reference_write,
                referent,
                final_ref,
            } => (
                owner,
                offset,
                ty,
                instance_size,
                reference_write,
                final_ref,
                referent,
            ),
        };
        let before = r.clone();
        let value = if ins.op == 0xb5 {
            Some(r.pop(k)?)
        } else {
            None
        };
        let id = r.pop(Ref)?;
        if let Some(desc) = reference_write {
            self.scalars.publish(f, value?);
            self.access(
                f,
                &before,
                ins.pc,
                Operation::Descriptor(TypeCheck::new(desc, self.classes[owner].loader)),
                value?,
            );
        }
        let ptr = self.field_address(f, &before, ins.pc, id, owner);
        let width = match ty {
            DataType::Boolean | DataType::Byte => I8,
            DataType::Char | DataType::Short => I16,
            DataType::Long | DataType::Double => I64,
            DataType::Int | DataType::Float | DataType::Reference(_) | DataType::Array { .. } => {
                I32
            }
            DataType::Unknown => return None,
        };
        // 字段偏移从头部之后算起，对齐则要看相对对象起点的实际位置。
        let position = OBJECT_HEADER_SIZE.checked_add(offset)?;
        if !position.is_multiple_of(width.bytes())
            || offset.checked_add(width.bytes())? > instance_size
        {
            return None;
        }
        // 编译时选择屏障，默认 Full GC 仍直接生成原子存取指令。
        if self.concurrent_gc && k == Ref {
            if let Some(v) = value {
                let bits = f.ins().uextend(I64, v);
                f.ins().store(MemFlagsData::new(), bits, self.slots, 0);
                self.access(f, &before, ins.pc, Operation::StoreReference(offset), id);
                return Some(());
            }
            if referent {
                self.access(f, &before, ins.pc, Operation::ReadReferent(offset), id);
                let raw = f.ins().load(I64, MemFlagsData::new(), self.slots, 0);
                r.stack.push(from_bits(f, raw, Ref));
                return Some(());
            }
        }
        let scalar = self.scalars.field(f, owner, id, offset);
        let offset = i32::try_from(position).ok()?;
        if let Some(v) = value {
            let v = if ty == DataType::Boolean {
                f.ins().band_imm(v, 1)
            } else {
                v
            };
            store(f, ptr, offset, width, Reg(k, v));
            if let Some(object) = self
                .fresh
                .get_mut(&id)
                .filter(|_| width.bytes() >= 4 && scalar.is_none())
            {
                let inst = f.func.layout.last_inst(f.current_block()?)?;
                object.record(f.func, ptr, position, inst);
            }
            if let Some((same, var)) = scalar {
                if k == Int && width == I32 {
                    let store = f.func.layout.last_inst(f.current_block()?)?;
                    self.loops.private.insert(store, same);
                }
                let old = f.use_var(var);
                let next = f.ins().select(same, v, old);
                f.def_var(var, next);
            }
        } else {
            let raw = if let Some((same, var)) = scalar {
                let cached = f.use_var(var);
                let miss = f.create_block();
                let done = f.create_block();
                let read = f.append_block_param(done, I32);
                f.ins().brif(same, done, &[cached.into()], miss, &[]);
                f.switch_to_block(miss);
                self.loops.misses.push(miss);
                let val = load(f, ptr, offset, width);
                f.ins().jump(done, &[val.into()]);
                f.switch_to_block(done);
                read
            } else {
                load(f, ptr, offset, width)
            };
            if let Some(object) = self
                .fresh
                .get_mut(&id)
                .filter(|_| width.bytes() >= 4 && scalar.is_none())
            {
                let inst = f.func.dfg.value_def(raw).inst()?;
                object.record(f.func, ptr, position, inst);
            }
            // 例如内部类指向外部对象的 final 字段。每次仍读字段，只复用相同编号的检查。
            if self.optimize_loop && final_ref && self.guards.stable.contains(&id) {
                self.guards.stable.insert(raw);
            }
            let raw = if ty == DataType::Boolean {
                f.ins().icmp_imm(IntCC::Equal, raw, 1)
            } else {
                raw
            };
            r.stack.push(widen(
                f,
                raw,
                k,
                width,
                matches!(ty, DataType::Byte | DataType::Short),
            ));
        }
        Some(())
    }

    fn check_reference_store(
        &mut self,
        f: &mut FunctionBuilder,
        before: &Registers,
        pc: usize,
        array: ArrayCheck,
        value: Value,
    ) {
        let ready = f.create_block();
        let slow = f.create_block();

        // 已核对数组类型和下标。null 可写入任何引用数组。
        let non_null = f.create_block();
        f.ins().brif(value, non_null, &[], ready, &[]);
        f.switch_to_block(non_null);

        // Object[][] 和 int[][] 的元素本身是数组，交给运行时判断维度和协变。
        let shape = f.ins().band_imm(array.tag, i64::from(SHAPE_MASK));
        let one_dim = f.ins().icmp_imm(IntCC::Equal, shape, (12 << 8) | 1);
        check(f, one_dim, slow);
        let component = f.ins().ushr_imm(array.tag, i64::from(CLASS_SHIFT));
        // 看实际数组的元素类。Object[] 变量也可能指向 String[]。
        if let Some(object) = self
            .classes
            .iter()
            .find(|c| c.class_name == "java/lang/Object")
        {
            let is_object = f.ins().icmp_imm(IntCC::Equal, component, object.id as i64);
            let typed = f.create_block();
            f.ins().brif(is_object, ready, &[], typed, &[]);
            f.switch_to_block(typed);
        }

        // 普通对象的类编号等于元素类编号时可直接写。子类和接口仍走完整检查。
        let offset = self.offset(f, value, slow);
        let ptr = self.address(f, offset);
        let (object, actual) = object_header(f, ptr);
        let same = f.ins().icmp(IntCC::Equal, actual, component);
        let exact = f.ins().band(object, same);
        f.ins().brif(exact, ready, &[], slow, &[]);

        f.switch_to_block(slow);
        let bits = f.ins().uextend(I64, value);
        f.ins().store(MemFlagsData::new(), bits, self.slots, 0);
        self.access(f, before, pc, Operation::ArrayStore, array.id);
        f.ins().jump(ready, &[]);
        f.switch_to_block(ready);
    }

    pub(super) fn array(
        &mut self,
        f: &mut FunctionBuilder,
        r: &mut Registers,
        ins: &Instruction,
    ) -> Option<()> {
        let before = r.clone();
        let write = (0x4f..=0x56).contains(&ins.op);
        let op = if write { ins.op - 0x21 } else { ins.op };
        let (k, ty, atype) = match op {
            0x2e => (Int, I32, 10),
            0x2f => (Long, I64, 11),
            0x30 => (Float, I32, 6),
            0x31 => (Double, I64, 7),
            0x32 => (Ref, I32, 12),
            0x33 => (Int, I8, 8),
            0x34 => (Int, I16, 5),
            0x35 => (Int, I16, 9),
            0xbe => (Int, I32, 0),
            _ => return None,
        };
        let value = if write { Some(r.pop(k)?) } else { None };
        let index = if op == 0xbe { None } else { Some(r.pop(Int)?) };
        let id = r.pop(Ref)?;
        let cached_header = self.loop_arrays.get(&id).copied();
        let Some(index) = index else {
            if let Some(array) = cached_header {
                r.stack.push(Reg(Int, array.length));
                return Some(());
            }
            let fail = f.create_block();
            let start = self.offset(f, id, fail);
            let ptr = self.address(f, start);
            let (tag, len) = array_header(f, ptr);
            let shape = f.ins().band_imm(tag, i64::from(SHAPE_MASK));
            let array = f.ins().icmp_imm(IntCC::NotEqual, shape, 0);
            self.checked(f, array, fail, &before, ins.pc);
            r.stack.push(Reg(Int, len));
            return Some(());
        };
        let block = f.current_block()?;
        let cached = self
            .last_array
            .filter(|a| a.block == block && a.id == id && a.index == index && a.op == op);
        let array = if let Some(a) = cached {
            a
        } else {
            let fail = f.create_block();
            let (start, tag, len) = if let Some(array) = cached_header {
                (array.start, array.tag, array.length)
            } else {
                let start = self.offset(f, id, fail);
                let ptr = self.address(f, start);
                let (tag, len) = array_header(f, ptr);
                (start, tag, len)
            };
            let mut boolean = None;
            let valid = if k == Ref {
                reference_array(f, tag)
            } else {
                let mut same = primitive_array(f, tag, atype);
                if op == 0x33 {
                    let b = primitive_array(f, tag, 4);
                    same = f.ins().bor(same, b);
                    boolean = Some(b);
                }
                same
            };
            let ok = if cached_header.is_some_and(|a| a.covers(f, index)) {
                valid
            } else {
                // 无符号比较同时拦住负下标。
                let inside = f.ins().icmp(IntCC::UnsignedLessThan, index, len);
                f.ins().band(inside, valid)
            };
            self.checked(f, ok, fail, &before, ins.pc);
            let array = ArrayCheck {
                block: f.current_block()?,
                id,
                index,
                op,
                start,
                tag,
                boolean,
            };
            self.last_array = Some(array);
            array
        };
        if let (Ref, Some(value)) = (k, value) {
            self.scalars.publish(f, value);
            self.check_reference_store(f, &before, ins.pc, array, value);
            if self.concurrent_gc {
                let v = f.ins().uextend(I64, value);
                let i = f.ins().uextend(I64, index);
                f.ins().store(MemFlagsData::new(), v, self.slots, 0);
                f.ins().store(MemFlagsData::new(), i, self.slots, 8);
                self.access(f, &before, ins.pc, Operation::StoreArrayReference, id);
                return Some(());
            }
        }
        let header = ARRAY_HEADER_SIZE;
        let ptr = self.address(f, array.start);
        let index = f.ins().uextend(I64, index);
        let delta = f.ins().imul_imm(index, ty.bytes() as i64);
        let ptr = f.ins().iadd(ptr, delta);
        if let Some(mut v) = value {
            if let Some(b) = array.boolean {
                let bit = f.ins().band_imm(v, 1);
                v = f.ins().select(b, bit, v);
            }
            store(f, ptr, header as i32, ty, Reg(k, v));
        } else {
            let raw = load(f, ptr, header as i32, ty);
            r.stack
                .push(widen(f, raw, k, ty, matches!(op, 0x33 | 0x35)));
        }
        Some(())
    }
}
