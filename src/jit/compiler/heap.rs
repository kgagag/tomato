//! 生成堆访问指令。引用仍是对象编号，只有在执行机器码时才换算成地址。
use super::*;
use crate::common::param::DataType;
use crate::jit::runtime::Runtime;
use crate::runtime::heap::{
    ARRAY_HEADER_SIZE, CLASS_SHIFT, OBJECT_HEADER_SIZE, PRESENT, SHAPE_MASK,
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
    let tag = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
    let shape = f.ins().band_imm(tag, i64::from(SHAPE_MASK));
    let object = f.ins().icmp_imm(IntCC::Equal, shape, 0);
    let class = f.ins().ushr_imm(tag, CLASS_SHIFT as i64);
    (object, class)
}

fn array_header(f: &mut FunctionBuilder, ptr: Value) -> (Value, Value) {
    (load(f, ptr, 0, I32), load(f, ptr, 4, I32))
}

pub(super) fn load(f: &mut FunctionBuilder, ptr: Value, offset: i32, ty: Type) -> Value {
    if ty == I32 || ty == I64 {
        let addr = f.ins().iadd_imm(ptr, i64::from(offset));
        return f.ins().atomic_load(ty, MemFlagsData::new(), addr);
    }
    let (base, shift) = word(f, ptr, offset);
    let bits = f.ins().atomic_load(I32, MemFlagsData::new(), base);
    let value = f.ins().ushr(bits, shift);
    f.ins().ireduce(ty, value)
}

pub(super) fn store(f: &mut FunctionBuilder, ptr: Value, offset: i32, ty: Type, Reg(k, v): Reg) {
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
pub(super) fn check(f: &mut FunctionBuilder, ok: Value, fail: Block) {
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
pub(super) fn reference_array(f: &mut FunctionBuilder, tag: Value) -> Value {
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

pub(super) enum ArrayAccess {
    Primitive(u8),
    Reference,
    StringStore(usize),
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

impl Registers {
    // 只考虑循环中不再改写的局部变量。多个常量下标共用一次长度检查。
    pub(super) fn loop_array_lengths(
        &self,
        code: &[Instruction],
        written: &[Option<usize>],
    ) -> Vec<Option<i32>> {
        let mut lengths = vec![None; self.locals.len()];
        for (pos, ins) in code.iter().enumerate() {
            if !matches!(ins.op, 0x19 | 0x2a..=0x2d) {
                continue;
            }
            let (_, slot) = local_slot(ins);
            if self.get(slot, Ref).is_none()
                || written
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
        lengths
    }
}

impl Output<'_> {
    // 只提前读不可变的数组头。空引用等情况从循环头解释，零次循环也不会提前抛错。
    pub(super) fn hoist_arrays(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        lengths: Vec<Option<i32>>,
        fixed: &mut Vec<(usize, Reg)>,
    ) {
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
            self.checked(f, ok, fail, r, pc);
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

    // 已解析的引用数组按类编号和维数精确匹配。不同类加载器、协变、
    // 未解析元素和分段数组仍走完整的运行时检查。
    pub(super) fn exact_array(
        &self,
        f: &mut FunctionBuilder,
        id: Value,
        rank: u8,
        base: &str,
    ) -> Option<Block> {
        let class = self
            .classes
            .iter()
            .find(|c| c.loader.namespace() == 0 && c.class_name == base)?;
        let expected = crate::runtime::heap::reference_array_tag(class.id as u32, rank, 12);
        let done = f.create_block();
        let test = f.create_block();
        let slow = f.create_block();
        f.ins().brif(id, test, &[], done, &[]);
        f.switch_to_block(test);
        let ptr = self.pointer(f, id, slow);
        let tag = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
        let exact = f.ins().icmp_imm(IntCC::Equal, tag, i64::from(expected));
        f.ins().brif(exact, done, &[], slow, &[]);
        f.switch_to_block(slow);
        Some(done)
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
        let ptr = self.pointer(f, id, fail);
        let tag = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
        let ok = if atype == 12 {
            reference_array(f, tag)
        } else {
            primitive_array(f, tag, atype)
        };
        self.checked(f, ok, fail, r, pc);
        f.ins().jump(done, &[]);
        f.switch_to_block(done);
    }

    // Operation 保持 Arc 存活。机器码嵌入槽的地址，每次读取实际的值。
    pub(super) fn static_field(
        &mut self,
        f: &mut FunctionBuilder,
        field: crate::jit::runtime::StaticField,
        immutable: bool,
    ) -> Value {
        if immutable {
            let ptr = f.ins().iconst(I64, field.slot() as i64);
            self.operations.push(Arc::new(Operation::Static(field)));
            return f.ins().atomic_load(I64, MemFlagsData::new(), ptr);
        }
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

    // Full GC 下直接使用带 PRESENT 位的偏移，基址一次减去标记值。
    pub(super) fn pointer(&self, f: &mut FunctionBuilder, id: Value, fail: Block) -> Value {
        if self.concurrent_gc {
            let start = self.offset(f, id, fail);
            return self.address(f, start);
        }
        let bits = self.location_bits(f, id, fail);
        let base = f.ins().load(
            I64,
            MemFlagsData::trusted().with_readonly().with_can_move(),
            self.table,
            offset_of!(Runtime, memory) as i32,
        );
        let adjusted = f.ins().iadd_imm(base, -i64::from(PRESENT));
        let offset = f.ins().uextend(I64, bits);
        f.ins().iadd(adjusted, offset)
    }

    fn location_bits(&self, f: &mut FunctionBuilder, id: Value, fail: Block) -> Value {
        // Runtime 的三个表头在整次机器码调用中固定，表项仍按原子语义读取。
        let flags = MemFlagsData::trusted().with_readonly().with_can_move();
        let count = f
            .ins()
            .load(I64, flags, self.table, offset_of!(Runtime, count) as i32);
        let id = f.ins().uextend(I64, id);
        // 编号 0 永不分配，下面的表项存活检查同时处理 null。
        let valid = f.ins().icmp(IntCC::UnsignedLessThan, id, count);
        check(f, valid, fail);

        // 地址表在堆存活期间不移动。GC 只更新表内的 32 位偏移。
        let map = f
            .ins()
            .load(I64, flags, self.table, offset_of!(Runtime, map) as i32);
        let delta = f.ins().ishl_imm(id, 2);
        let entry = f.ins().iadd(map, delta);
        let bits = f.ins().atomic_load(I32, MemFlagsData::new(), entry);
        let live = f.ins().icmp_imm(IntCC::NotEqual, bits, 0);
        check(f, live, fail);
        bits
    }

    pub(super) fn offset(&self, f: &mut FunctionBuilder, id: Value, fail: Block) -> Value {
        let bits = self.location_bits(f, id, fail);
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

    pub(super) fn address(&self, f: &mut FunctionBuilder, offset: Value) -> Value {
        let base = f.ins().load(
            I64,
            MemFlagsData::trusted().with_readonly().with_can_move(),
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
        if self.optimize_loop {
            self.loops.null_edges.insert(f.current_block().unwrap(), 1);
        }
        f.ins().brif(id, nonnull, &[], done, &[]);
        f.switch_to_block(nonnull);
        let ptr = self.pointer(f, id, slow);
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
        let cached = self.guards.shared(f, id, guards::Check::Receiver(class));
        let fail = alternate.unwrap_or_else(|| f.create_block());
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let raw = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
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
        // 紧邻 checkcast 的 getfield 可以沿用精确匹配时的偏移。
        // null、子类和分段对象保留原有的字段检查。
        let reuse = self
            .last_cast
            .filter(|(block, this)| {
                Some(*block) == f.current_block()
                    && this.id == id
                    && self.inherits(this.class, owner)
            })
            .map(|(_, this)| {
                let ok = f
                    .ins()
                    .icmp_imm(IntCC::NotEqual, this.offset, UNKNOWN_OFFSET);
                let done = f.create_block();
                f.append_block_param(done, I64);
                let other = f.create_block();
                let ptr = self.address(f, this.offset);
                f.ins().brif(ok, done, &[ptr.into()], other, &[]);
                f.switch_to_block(other);
                done
            });
        let cached = self.guards.shared(f, id, guards::Check::Field(owner));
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
        let ptr = if let Some(done) = reuse {
            f.ins().jump(done, &[ptr.into()]);
            f.switch_to_block(done);
            f.block_params(done)[0]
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
            Field::Static { field, immutable } => {
                let raw = self.static_field(f, field, immutable);
                if self.optimize_loop && immutable && k != Ref {
                    self.loops
                        .final_reads
                        .insert(f.func.dfg.value_def(raw).inst()?);
                }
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
            if self.optimize_loop && ty == DataType::Int && scalar.is_none() {
                let inst = f.func.layout.last_inst(f.current_block()?)?;
                self.loops.int_fields.insert(inst, position);
            }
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
            if self.optimize_loop && ty == DataType::Int && scalar.is_none() {
                let inst = f.func.dfg.value_def(raw).inst()?;
                self.loops.int_fields.insert(inst, position);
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

    pub(super) fn check_reference_store(
        &mut self,
        f: &mut FunctionBuilder,
        before: &Registers,
        pc: usize,
        array: Value,
        array_tag: Value,
        value: Value,
    ) {
        let ready = f.create_block();
        let slow = f.create_block();

        let cache = self.guards.store(f, array, value);
        // 已核对数组类型和下标。null 可写入任何引用数组。
        let non_null = f.create_block();
        f.ins().brif(value, non_null, &[], ready, &[]);
        f.switch_to_block(non_null);

        // 新数组的实际类型由分配指令确定。只有维度恰好多一层、底层类型与
        // 类编号完全相同的目标能直接接受它。协变和未解析的组件仍交给运行时。
        if let Some(&tag) = self.array_tags.get(&value) {
            if tag as u8 != u8::MAX {
                let exact = f
                    .ins()
                    .icmp_imm(IntCC::Equal, array_tag, i64::from(tag + 1));
                let other = f.create_block();
                f.ins().brif(exact, ready, &[], other, &[]);
                f.switch_to_block(other);
            }
        }
        let shape = f.ins().band_imm(array_tag, i64::from(SHAPE_MASK));
        let one_dim = f.ins().icmp_imm(IntCC::Equal, shape, (12 << 8) | 1);
        check(f, one_dim, slow);
        let component = f.ins().ushr_imm(array_tag, i64::from(CLASS_SHIFT));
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

        // 已知是 String 的结果写入 String[] 时无需重新读取刚分配的对象头。
        if self
            .known_types
            .get(&value)
            .is_some_and(|ty| ty == "Ljava/lang/String;")
        {
            if let Some(string) = self
                .classes
                .iter()
                .find(|c| c.loader == Loader::Bootstrap && c.class_name == "java/lang/String")
            {
                let same = f.ins().icmp_imm(IntCC::Equal, component, string.id as i64);
                let other = f.create_block();
                f.ins().brif(same, ready, &[], other, &[]);
                f.switch_to_block(other);
            }
        }
        // 已分配对象的确切类号无需再查地址表。其他值仍检查实际对象头。
        let exact = if let Some(obj) = self.fresh.get(&value) {
            f.ins()
                .icmp_imm(IntCC::Equal, component, i64::from(obj.receiver.class))
        } else {
            let ptr = self.pointer(f, value, slow);
            let (object, actual) = object_header(f, ptr);
            let same = f.ins().icmp(IntCC::Equal, actual, component);
            f.ins().band(object, same)
        };
        f.ins().brif(exact, ready, &[], slow, &[]);

        f.switch_to_block(slow);
        let bits = f.ins().uextend(I64, value);
        f.ins().store(MemFlagsData::new(), bits, self.slots, 0);
        self.access(f, before, pc, Operation::ArrayStore, array);
        f.ins().jump(ready, &[]);
        f.switch_to_block(ready);
        if let Some((site, key)) = cache {
            // 未解析组件和多维数组继续按运行时的加载器规则检查。
            let shape = f.ins().band_imm(array_tag, i64::from(SHAPE_MASK));
            let resolved = f.ins().icmp_imm(IntCC::Equal, shape, (12 << 8) | 1);
            let zero = f.ins().iconst(I32, 0);
            let valid = f.ins().select(resolved, array, zero);
            site.remember(f, valid, key);
        }
    }

    // Full GC 下，循环里同一访问点只复用通过类型检查的数组头。每轮重读对象编号，
    // 仍检查当前下标。普通入口、OSR 和 GC 后恢复都会重新初始化 guards。
    pub(super) fn guarded_array(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        id: Value,
        kind: ArrayAccess,
    ) -> Option<(Value, Value)> {
        if self.concurrent_gc {
            return None;
        }
        let site = self.guards.offset(f, id);
        if site.is_none() && !matches!(kind, ArrayAccess::StringStore(_)) {
            return None;
        }
        let fail = f.create_block();
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let tag = f.ins().load(I32, MemFlagsData::new(), ptr, 0);
        let valid =
            match kind {
                ArrayAccess::Primitive(8) => {
                    let bytes = primitive_array(f, tag, 8);
                    let bools = primitive_array(f, tag, 4);
                    f.ins().bor(bytes, bools)
                }
                ArrayAccess::Primitive(atype) => primitive_array(f, tag, atype),
                ArrayAccess::Reference => reference_array(f, tag),
                ArrayAccess::StringStore(class) => {
                    let array_tag = |class: usize| ((class as i64) << CLASS_SHIFT) | 0xc01;
                    let typed = f.ins().icmp_imm(IntCC::Equal, tag, array_tag(class));
                    if let Some(object) = self.classes.iter().find(|c| {
                        c.loader == Loader::Bootstrap && c.class_name == "java/lang/Object"
                    }) {
                        let objects = f.ins().icmp_imm(IntCC::Equal, tag, array_tag(object.id));
                        f.ins().bor(typed, objects)
                    } else {
                        typed
                    }
                }
            };
        self.checked(f, valid, fail, r, pc);
        let len = f.ins().load(I32, MemFlagsData::new(), ptr, 4);
        if let Some(site) = site {
            // 低 32 位为堆偏移，高 32 位为不可变的数组长度。元素内容不缓存。
            let upper = f.ins().uextend(I64, len);
            let upper = f.ins().ishl_imm(upper, 32);
            let data = f.ins().bor(upper, start);
            let data = site.remember(f, id, data);
            let upper = f.ins().ushr_imm(data, 32);
            let len = f.ins().ireduce(I32, upper);
            let start = f.ins().band_imm(data, 0xffffffff);
            Some((start, len))
        } else {
            Some((start, len))
        }
    }

    pub(super) fn string_element(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        id: Value,
        index: Value,
        string: usize,
    ) -> Option<Value> {
        let (start, len) = self.guarded_array(f, r, pc, id, ArrayAccess::StringStore(string))?;
        let ptr = self.address(f, start);
        let ok = f.ins().icmp(IntCC::UnsignedLessThan, index, len);
        self.guard(f, ok, r, pc);
        let index = f.ins().uextend(I64, index);
        let pos = f.ins().ishl_imm(index, 2);
        let base = f.ins().iadd_imm(ptr, 8);
        Some(f.ins().iadd(base, pos))
    }

    pub(super) fn array(
        &mut self,
        f: &mut FunctionBuilder,
        r: &mut Registers,
        ins: &Instruction,
    ) -> Option<()> {
        // 数组检查只有退出边，成功路径仍由先前的字段检查支配。
        let field = self
            .last_field
            .filter(|last| Some(last.block) == f.current_block());
        self.array_at(f, r, ins.op, ins.pc, &r.clone())?;
        if let Some(last) = field {
            self.last_field = Some(FieldCheck {
                block: f.current_block()?,
                ..last
            });
        }
        Some(())
    }

    // 合并多条字节码时，数组检查失败必须恢复整个片段执行前的状态。
    pub(super) fn array_at(
        &mut self,
        f: &mut FunctionBuilder,
        r: &mut Registers,
        opcode: u8,
        pc: usize,
        before: &Registers,
    ) -> Option<()> {
        let write = (0x4f..=0x56).contains(&opcode);
        let op = if write { opcode - 0x21 } else { opcode };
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
            let ptr = self.pointer(f, id, fail);
            let (tag, len) = array_header(f, ptr);
            let shape = f.ins().band_imm(tag, i64::from(SHAPE_MASK));
            let array = f.ins().icmp_imm(IntCC::NotEqual, shape, 0);
            self.checked(f, array, fail, before, pc);
            r.stack.push(Reg(Int, len));
            return Some(());
        };
        let block = f.current_block()?;
        let cached = self
            .last_array
            .filter(|a| a.block == block && a.id == id && a.index == index && a.op == op);
        let access = if k == Ref {
            ArrayAccess::Reference
        } else {
            ArrayAccess::Primitive(atype)
        };
        let array = if let Some(a) = cached {
            a
        } else if let Some((start, len)) = cached_header
            .is_none()
            .then(|| self.guarded_array(f, before, pc, id, access))
            .flatten()
        {
            let valid = f.ins().icmp(IntCC::UnsignedLessThan, index, len);
            self.guard(f, valid, before, pc);
            // 引用写入仍须检查实际元素类型，bastore 需区分 byte 和 boolean。
            let tag = if k == Ref || op == 0x33 {
                let ptr = self.address(f, start);
                f.ins().load(I32, MemFlagsData::new(), ptr, 0)
            } else {
                f.ins().iconst(I32, (i64::from(atype) << 8) | 1)
            };
            let boolean = (op == 0x33).then(|| primitive_array(f, tag, 4));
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
            self.checked(f, ok, fail, before, pc);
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
            self.check_reference_store(f, before, pc, array.id, array.tag, value);
            if self.concurrent_gc {
                let v = f.ins().uextend(I64, value);
                let i = f.ins().uextend(I64, index);
                f.ins().store(MemFlagsData::new(), v, self.slots, 0);
                f.ins().store(MemFlagsData::new(), i, self.slots, 8);
                self.access(f, before, pc, Operation::StoreArrayReference, id);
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
