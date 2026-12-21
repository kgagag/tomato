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

impl Output {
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
        self.spill(f, r, pc);
        f.switch_to_block(pass);
    }

    fn offset(&self, f: &mut FunctionBuilder, id: Value, fail: Block) -> Value {
        let fixed = MemFlagsData::new().with_readonly();
        let count = f
            .ins()
            .load(I64, fixed, self.table, offset_of!(Runtime, count) as i32);
        let id = f.ins().uextend(I64, id);
        let non_null = f.ins().icmp_imm(IntCC::NotEqual, id, 0);
        let valid = f.ins().icmp(IntCC::UnsignedLessThan, id, count);
        let ok = f.ins().band(non_null, valid);
        check(f, ok, fail);

        // VM 锁内不会分配或压缩。表项是有效对象的起始偏移，已释放项为 u32::MAX。
        let map = f
            .ins()
            .load(I64, fixed, self.table, offset_of!(Runtime, map) as i32);
        let index = f.ins().ishl_imm(id, 2);
        let entry = f.ins().iadd(map, index);
        let offset = f.ins().load(I32, fixed, entry, 0);
        let offset = f.ins().uextend(I64, offset);
        let used = f
            .ins()
            .load(I64, fixed, self.table, offset_of!(Runtime, used) as i32);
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
    ) -> Receiver {
        let fail = f.create_block();
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let flag = load(f, ptr, 0, I8);
        let object = f.ins().icmp_imm(IntCC::Equal, flag, OBJECT_FLAG as i64);
        let actual = load(f, ptr, 2, I32);
        let same = f.ins().icmp_imm(IntCC::Equal, actual, class as i64);
        let ok = f.ins().band(object, same);
        self.checked(f, ok, fail, r, pc);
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
        if let Some(this) = self.parents.last().and_then(|p| p.receiver.as_ref()) {
            if this.id == id && this.class as usize == owner {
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
        let (owner, offset, ty, instance_size) = match field {
            Field::Static(class, name) => {
                let zero = f.ins().iconst(I32, 0);
                self.access(f, r, ins.pc, Operation::Static(class, name), zero);
                r.stack.push(read(f, self.slots, 0, k));
                return Some(());
            }
            Field::Instance {
                owner,
                offset,
                ty,
                instance_size,
            } => (owner, offset, ty, instance_size),
        };
        let before = r.clone();
        let value = if ins.op == 0xb5 {
            Some(r.pop(k)?)
        } else {
            None
        };
        let id = r.pop(Ref)?;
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
            0x32 if !write => (Ref, I32, 12),
            0x33 => (Int, I8, 8),
            0x34 => (Int, I16, 5),
            0x35 => (Int, I16, 9),
            0xbe => (Int, I32, 0),
            _ => return None,
        };
        let value = if write { Some(r.pop(k)?) } else { None };
        let index = if op == 0xbe { None } else { Some(r.pop(Int)?) };
        let id = r.pop(Ref)?;
        let fail = f.create_block();
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let flag = load(f, ptr, 0, I8);
        let len = load(f, ptr, 2, I32);
        let Some(index) = index else {
            let array = f.ins().icmp_imm(IntCC::NotEqual, flag, OBJECT_FLAG as i64);
            self.checked(f, array, fail, &before, ins.pc);
            r.stack.push(Reg(Int, len));
            return Some(());
        };
        // 无符号比较同时拦住负下标。类型和宽度匹配后才计算元素地址。
        let inside = f.ins().icmp(IntCC::UnsignedLessThan, index, len);
        let mut boolean = None;
        let (valid, header) = if k == Ref {
            let refs = f
                .ins()
                .icmp_imm(IntCC::Equal, flag, REFERENCE_ARRAY_FLAG as i64);
            let multi = f
                .ins()
                .icmp_imm(IntCC::Equal, flag, REFERENCE_ARRAY_MULTI_FLAG as i64);
            (f.ins().bor(refs, multi), ARRAY_HEADER_SIZE_REFERENCE)
        } else {
            let basic = f.ins().icmp_imm(IntCC::Equal, flag, 0);
            let rank = load(f, ptr, 6, I8);
            let one = f.ins().icmp_imm(IntCC::Equal, rank, 1);
            let basic = f.ins().band(basic, one);
            let actual = load(f, ptr, 7, I8);
            let mut same = f.ins().icmp_imm(IntCC::Equal, actual, atype);
            if op == 0x33 {
                let b = f.ins().icmp_imm(IntCC::Equal, actual, 4);
                same = f.ins().bor(same, b);
                boolean = Some(b);
            }
            (f.ins().band(basic, same), ARRAY_HEADER_SIZE_BASIC)
        };
        let ok = f.ins().band(inside, valid);
        self.checked(f, ok, fail, &before, ins.pc);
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
