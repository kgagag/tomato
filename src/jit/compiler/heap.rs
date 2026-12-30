//! 生成堆访问指令。引用是以 8 字节为单位的偏移加一。
mod address;
mod array;
mod barrier;
mod checks;
mod field;
mod object;
mod types;

use super::*;
use crate::common::param::DataType;
use crate::jit::runtime::Runtime;
use crate::runtime::heap::{ARRAY_HEADER_SIZE, CLASS_SHIFT, OBJECT_HEADER_SIZE, SHAPE_MASK};
use std::mem::offset_of;

// 与 Heap::read/write 一样按字段宽度访问，窄字段更新保留同一字中的其它字段。
fn word(f: &mut Function, ptr: Value, offset: i32) -> (Value, Value) {
    let addr = f.iadd_imm(ptr, i64::from(offset));
    let base = f.band_imm(addr, -4);
    // 32 位移位只取距离的低 5 位，地址左移 3 位后只剩字内偏移参与移位。
    let addr = f.ireduce(I32, addr);
    (base, f.ishl_imm(addr, 3))
}

// 对象头只占 4 字节，旁边可能是被其它线程修改的字段，不能合成 64 位读。
fn split_header(f: &mut Function, tag: Value) -> (Value, Value) {
    let shape = f.band_imm(tag, i64::from(SHAPE_MASK));
    let object = f.icmp_imm(IntCC::Equal, shape, 0);
    let class = f.ushr_imm(tag, CLASS_SHIFT as i64);
    (object, class)
}

fn array_header(f: &mut Function, ptr: Value) -> (Value, Value) {
    // 已经以 Acquire 验过起始位。数组头的两个字在发布后不再变化。
    (
        f.load(I32, Memory::ReadOnly, ptr, 0),
        f.load(I32, Memory::ReadOnly, ptr, 4),
    )
}

// 标准库内建也必须核对字段声明，不能把定制运行库的 volatile 当作普通字段。
pub(super) fn plain_offset(class: &Class, name: &str, desc: &str) -> Option<u32> {
    use crate::classfile::class::FieldAccessFlag as Flag;
    let flags = class.field_info.get(name)?.access_flag;
    if Flag::Volatile.is_set(flags) || Flag::Static.is_set(flags) {
        return None;
    }
    concat::offset(class, name, desc)
}

pub(super) fn load(f: &mut Function, ptr: Value, offset: i32, ty: Type) -> Value {
    if ty == I32 || ty == I64 {
        let addr = f.iadd_imm(ptr, i64::from(offset));
        return f.atomic_load(ty, addr);
    }
    let (base, shift) = word(f, ptr, offset);
    let bits = f.atomic_load(I32, base);
    let value = f.ushr(bits, shift);
    f.ireduce(ty, value)
}

pub(super) fn store(f: &mut Function, ptr: Value, offset: i32, ty: Type, Reg(k, v): Reg) {
    if ty == I32 || ty == I64 {
        let raw = if matches!(k, Float | Double) {
            f.bitcast(ty, v)
        } else {
            v
        };
        let base = f.iadd_imm(ptr, i64::from(offset));
        f.atomic_store(raw, base);
        return;
    }
    let (base, shift) = word(f, ptr, offset);
    let bits = (1i64 << ty.bits()) - 1;
    let mask = f.iconst(I32, bits);
    let truncated = match f.constant(v) {
        Some(n) => f.iconst(I32, n & bits),
        None => f.band(v, mask),
    };
    let value = if f.constant(truncated) == Some(0) {
        truncated
    } else {
        f.ishl(truncated, shift)
    };
    let mask = f.ishl(mask, shift);
    f.atomic_masked_store(base, mask, value);
}

fn widen(f: &mut Function, raw: Value, k: Kind, ty: Type, signed: bool) -> Reg {
    Reg(
        k,
        match k {
            Float | Double => f.bitcast(k.ty(), raw),
            Int if ty != I32 && signed => f.sextend(I32, raw),
            Int if ty != I32 => f.uextend(I32, raw),
            _ => raw,
        },
    )
}

// 同一条字节码的所有检查共用一个回退点，失败时还原到本条指令之前。
pub(super) fn check(f: &mut Function, ok: Value, fail: Block) {
    let next = f.create_block();
    f.brif(ok, next, &[], fail, &[]);
    f.switch_to_block(next);
}

// 只沿唯一来路复用完全相同的数组、下标和元素类型。数组内容仍逐次读取。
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
pub(super) fn reference_array(f: &mut Function, tag: Value) -> Value {
    let shape = f.band_imm(tag, i64::from(SHAPE_MASK));
    f.icmp_imm(IntCC::UnsignedGreaterThanOrEqual, shape, 12)
}

fn primitive_array(f: &mut Function, tag: Value, atype: u8) -> Value {
    f.icmp_imm(IntCC::Equal, tag, i64::from(atype))
}

pub(super) struct ArraySlot {
    pub ptr: Value,
    pub array: Value,
    pub index: Value,
}

pub(super) enum ArrayAccess {
    Any,
    Primitive(u8),
    Reference,
    StringStore(usize),
}

// 已验证的对象地址，仅沿没有其他入口的后续路径传递。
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
    fn covers(&self, f: &Function, index: Value) -> bool {
        f.constant(index)
            .is_some_and(|n| (0..i64::from(self.min_length)).contains(&n))
    }
}

impl Registers {
    // 只考虑循环中不再改写的局部变量。多个常量下标共用一次长度检查。
    pub(super) fn loop_array_lengths(
        &self,
        code: &[Instruction],
        written: &[Option<usize>],
    ) -> Vec<Option<i32>> {
        // 仅提升循环头第一个基本块中的访问。第一条分支可以跳过整个循环体，
        // 也可以绕过同一数组上更大的下标。后续检查由快速路径在首轮执行。
        let end = code
            .iter()
            .position(|i| {
                i.dest.is_some() || !i.cases.is_empty() || matches!(i.op, 0xac..=0xb1 | 0xbf)
            })
            .unwrap_or(code.len());
        let code = &code[..end];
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
    // Operation 保持 Arc 存活。机器码嵌入槽的地址，每次读取实际的值。
    pub(super) fn static_field(
        &mut self,
        f: &mut Function,
        field: crate::jit::runtime::StaticField,
        direct: bool,
    ) -> Value {
        if direct {
            let ptr = f.iconst(I64, field.slot() as i64);
            self.operations.push(Arc::new(Operation::Static(field)));
            return f.atomic_load(I64, ptr);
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
        f: &mut Function,
        ok: Value,
        fail: Block,
        r: &Registers,
        pc: usize,
    ) {
        self.checked_at(f, ok, fail, r, pc, ResumeKind::Guard);
    }

    fn checked_at(
        &mut self,
        f: &mut Function,
        ok: Value,
        fail: Block,
        r: &Registers,
        pc: usize,
        kind: ResumeKind,
    ) {
        let pass = f.create_block();
        f.brif(ok, pass, &[], fail, &[]);
        f.switch_to_block(fail);
        f.set_cold_block(fail);
        self.spill(f, r, pc, kind);
        f.switch_to_block(pass);
    }
}
