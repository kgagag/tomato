//! 生成堆访问指令。引用仍是对象编号，只有在执行机器码时才换算成地址。
use super::*;
use crate::common::param::DataType;
use crate::jit::runtime::Runtime;
use crate::runtime::heap::{
    ARRAY_HEADER_SIZE_BASIC, ARRAY_HEADER_SIZE_REFERENCE, OBJECT_FLAG, OBJECT_HEADER_SIZE,
    REFERENCE_ARRAY_FLAG, REFERENCE_ARRAY_MULTI_FLAG,
};
use cranelift_codegen::ir::Type;
use std::mem::offset_of;

// 堆中的多字节数值为大端序，字段和引用数组元素可能不对齐。
fn swap(f: &mut FunctionBuilder, value: Value, ty: Type) -> Value {
    if cfg!(target_endian = "little") && ty != I8 {
        f.ins().bswap(value)
    } else {
        value
    }
}

fn load(f: &mut FunctionBuilder, ptr: Value, offset: i32, ty: Type) -> Value {
    let raw = f.ins().load(ty, MemFlagsData::new(), ptr, offset);
    swap(f, raw, ty)
}

fn store(f: &mut FunctionBuilder, ptr: Value, offset: i32, ty: Type, Reg(k, v): Reg) {
    let raw = match k {
        Float | Double => f.ins().bitcast(ty, MemFlagsData::new(), v),
        Int if ty != I32 => f.ins().ireduce(ty, v),
        _ => v,
    };
    let raw = swap(f, raw, ty);
    f.ins().store(MemFlagsData::new(), raw, ptr, offset);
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
    boolean: Option<Value>,
}

fn primitive_type(f: &mut FunctionBuilder, ptr: Value, flag: Value, fail: Block) -> (Value, Value) {
    let basic = f.ins().icmp_imm(IntCC::Equal, flag, 0);
    // 普通对象的头只有 6 字节，确认是基本类型数组后才可读第 7、8 字节。
    check(f, basic, fail);
    let rank = load(f, ptr, 6, I8);
    let one = f.ins().icmp_imm(IntCC::Equal, rank, 1);
    (one, load(f, ptr, 7, I8))
}

impl Output<'_> {
    pub(super) fn check_primitive_array(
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
        let flag = load(f, ptr, 0, I8);
        let (one, actual) = primitive_type(f, ptr, flag, fail);
        let same = f.ins().icmp_imm(IntCC::Equal, actual, i64::from(atype));
        let ok = f.ins().band(one, same);
        self.checked(f, ok, fail, r, pc);
        f.ins().jump(done, &[]);
        f.switch_to_block(done);
    }

    // 机器码执行期间持有 Vm 锁，putstatic 会退出机器码，volatile 不会进入这里。
    // 把读取放到循环外，每次进入机器码重新读一次，不跨调用缓存值或字段地址。
    fn static_field(&mut self, f: &mut FunctionBuilder, class: usize, name: String) -> Value {
        use cranelift_codegen::cursor::{Cursor, FuncCursor};
        let key = (class, name);
        if let Some(&reg) = self.statics.get(&key) {
            return reg;
        }
        let mut sig = cranelift_codegen::ir::Signature::new(f.func.signature.call_conv);
        sig.params.extend([I64, I32].map(AbiParam::new));
        sig.returns.push(AbiParam::new(I64));
        let sig = f.import_signature(sig);
        let mut entry = FuncCursor::new(f.func).at_inst(self.entry_jump);
        let index = entry.ins().iconst(I32, self.operations.len() as i64);
        self.operations
            .push(Operation::Static(class, key.1.clone()));
        let func = entry.ins().iconst(
            I64,
            crate::jit::runtime::read_static as *const () as usize as i64,
        );
        let call = entry.ins().call_indirect(sig, func, &[self.table, index]);
        let raw = entry.func.dfg.inst_results(call)[0];
        self.statics.insert(key, raw);
        raw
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
        let non_null = f.ins().icmp_imm(IntCC::NotEqual, id, 0);
        let valid = f.ins().icmp(IntCC::UnsignedLessThan, id, count);
        let ok = f.ins().band(non_null, valid);
        check(f, ok, fail);

        // 分配后运行时会更新表指针，机器码内不会压缩。表项是有效对象的起始偏移，已释放项为 u32::MAX。
        let map = f
            .ins()
            .load(I64, flags, self.table, offset_of!(Runtime, map) as i32);
        let index = f.ins().ishl_imm(id, 2);
        let entry = f.ins().iadd(map, index);
        let offset = f.ins().load(I32, flags, entry, 0);
        let offset = f.ins().uextend(I64, offset);
        let used = f
            .ins()
            .load(I64, flags, self.table, offset_of!(Runtime, used) as i32);
        let live = f.ins().icmp(IntCC::UnsignedLessThan, offset, used);
        check(f, live, fail);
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
        let fail = alternate.unwrap_or_else(|| f.create_block());
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let flag = load(f, ptr, 0, I8);
        let object = f.ins().icmp_imm(IntCC::Equal, flag, OBJECT_FLAG as i64);
        let actual = load(f, ptr, 2, I32);
        let same = f.ins().icmp_imm(IntCC::Equal, actual, class as i64);
        let ok = f.ins().band(object, same);
        if alternate.is_some() {
            check(f, ok, fail);
        } else {
            self.checked(f, ok, fail, r, pc);
        }
        Receiver {
            id,
            class,
            offset: start,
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
        if let Some(this) = self.known_receiver(id) {
            if self.inherits(this.class, &self.classes[owner].class_name) {
                return self.address(f, this.offset);
            }
        }
        let fail = f.create_block();
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let flag = load(f, ptr, 0, I8);
        let object = f.ins().icmp_imm(IntCC::Equal, flag, OBJECT_FLAG as i64);
        self.checked(f, object, fail, before, pc);
        let actual = load(f, ptr, 2, I32);
        let same = f.ins().icmp_imm(IntCC::Equal, actual, owner as i64);
        // 同类直接访问。子类沿用元空间的继承关系检查，保留父类字段的偏移。
        let ready = f.create_block();
        let other = f.create_block();
        f.ins().brif(same, ready, &[], other, &[]);
        f.switch_to_block(other);
        self.access(f, before, pc, Operation::Subclass(owner), actual);
        f.ins().jump(ready, &[]);
        f.switch_to_block(ready);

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
        let (owner, offset, ty, instance_size, reference_write) = match field {
            Field::Static(class, name) => {
                let raw = self.static_field(f, class, name);
                r.stack.push(from_bits(f, raw, k));
                return Some(());
            }
            Field::Instance {
                owner,
                offset,
                ty,
                instance_size,
                reference_write,
            } => (owner, offset, ty, instance_size, reference_write),
        };
        let before = r.clone();
        let value = if ins.op == 0xb5 {
            Some(r.pop(k)?)
        } else {
            None
        };
        let id = r.pop(Ref)?;
        if let Some(desc) = reference_write {
            self.access(f, &before, ins.pc, Operation::Descriptor(desc), value?);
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
        if offset.checked_add(width.bytes())? > instance_size {
            return None;
        }
        let offset = i32::try_from(OBJECT_HEADER_SIZE.checked_add(offset)?).ok()?;
        if let Some(v) = value {
            let v = if ty == DataType::Boolean {
                f.ins().band_imm(v, 1)
            } else {
                v
            };
            store(f, ptr, offset, width, Reg(k, v));
        } else {
            let raw = load(f, ptr, offset, width);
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
        let Some(index) = index else {
            let fail = f.create_block();
            let start = self.offset(f, id, fail);
            let ptr = self.address(f, start);
            let flag = load(f, ptr, 0, I8);
            let len = load(f, ptr, 2, I32);
            let array = f.ins().icmp_imm(IntCC::NotEqual, flag, OBJECT_FLAG as i64);
            self.checked(f, array, fail, &before, ins.pc);
            r.stack.push(Reg(Int, len));
            return Some(());
        };
        let block = f.current_block()?;
        let cached = self
            .last_array
            .filter(|a| a.block == block && a.id == id && a.index == index && a.op == op);
        let (start, boolean) = if let Some(a) = cached {
            (a.start, a.boolean)
        } else {
            let fail = f.create_block();
            let start = self.offset(f, id, fail);
            let ptr = self.address(f, start);
            let flag = load(f, ptr, 0, I8);
            let len = load(f, ptr, 2, I32);
            // 无符号比较同时拦住负下标。类型和宽度匹配后才计算元素地址。
            let inside = f.ins().icmp(IntCC::UnsignedLessThan, index, len);
            let mut boolean = None;
            let valid = if k == Ref {
                let refs = f
                    .ins()
                    .icmp_imm(IntCC::Equal, flag, REFERENCE_ARRAY_FLAG as i64);
                let multi = f
                    .ins()
                    .icmp_imm(IntCC::Equal, flag, REFERENCE_ARRAY_MULTI_FLAG as i64);
                f.ins().bor(refs, multi)
            } else {
                let (one, actual) = primitive_type(f, ptr, flag, fail);
                let mut same = f.ins().icmp_imm(IntCC::Equal, actual, atype);
                if op == 0x33 {
                    let b = f.ins().icmp_imm(IntCC::Equal, actual, 4);
                    same = f.ins().bor(same, b);
                    boolean = Some(b);
                }
                f.ins().band(one, same)
            };
            let ok = f.ins().band(inside, valid);
            self.checked(f, ok, fail, &before, ins.pc);
            self.last_array = Some(ArrayCheck {
                block: f.current_block()?,
                id,
                index,
                op,
                start,
                boolean,
            });
            (start, boolean)
        };
        if let (Ref, Some(value)) = (k, value) {
            let bits = f.ins().uextend(I64, value);
            f.ins().store(MemFlagsData::new(), bits, self.slots, 0);
            self.access(f, &before, ins.pc, Operation::ArrayStore, id);
        }
        let header = if k == Ref {
            ARRAY_HEADER_SIZE_REFERENCE
        } else {
            ARRAY_HEADER_SIZE_BASIC
        };
        let ptr = self.address(f, start);
        let index = f.ins().uextend(I64, index);
        let delta = f.ins().imul_imm(index, ty.bytes() as i64);
        let ptr = f.ins().iadd(ptr, delta);
        if let Some(mut v) = value {
            if let Some(b) = boolean {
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
