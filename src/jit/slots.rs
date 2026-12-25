//! 解释器和机器码通过临时槽交换栈值。引用始终是 Tomato 对象编号，不保存堆地址。
use crate::common::value::StackFrameValue as Java;
use cranelift_codegen::ir::{types::*, Type};

pub(super) const SLOTS: usize = 512;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Int,
    Long,
    Float,
    Double,
    Ref,
    Empty,
    Tail,
}
use Kind::*;

impl Kind {
    pub fn of(v: Java) -> Option<Self> {
        Some(match v {
            Java::Long(_) => Long,
            Java::Float(_) => Float,
            Java::Double(_) => Double,
            Java::Null | Java::Reference(_) => Ref,
            Java::Uninitialized => Empty,
            Java::WideTail => Tail,
            _ => {
                v.int_value()?;
                Int
            }
        })
    }

    pub fn ty(self) -> Type {
        match self {
            Long => I64,
            Double => F64,
            Float => F32,
            _ => I32,
        }
    }

    pub fn wide(self) -> bool {
        matches!(self, Long | Double)
    }

    pub fn unpack(self, x: u64) -> Java {
        match self {
            Int => Java::Int(x as i32),
            Long => Java::Long(x as i64),
            Float => Java::Float(f32::from_bits(x as u32)),
            Double => Java::Double(f64::from_bits(x)),
            Ref if x == 0 => Java::Null,
            Ref => Java::Reference(x as u32),
            Empty => Java::Uninitialized,
            Tail => Java::WideTail,
        }
    }
}

pub(super) fn pack(v: Java) -> u64 {
    match v {
        Java::Long(x) => x as u64,
        Java::Float(x) => x.to_bits() as u64,
        Java::Double(x) => x.to_bits(),
        Java::Reference(id) => id as u64,
        _ => v.int_value().unwrap_or(0) as u64,
    }
}

// Java 栈中 long/double 是一个值，在局部变量表里占两个位置。
pub(super) fn arguments(args: &[Java], input: &[Kind], slots: &mut [u64]) -> bool {
    let mut i = 0;
    for &arg in args {
        let Some(kind) = Kind::of(arg) else {
            return false;
        };
        if input.get(i) != Some(&kind) {
            return false;
        }
        slots[i] = pack(arg);
        i += 1;
        if kind.wide() {
            if input.get(i) != Some(&Tail) {
                return false;
            }
            i += 1;
        }
    }
    input[i..].iter().all(|&k| k == Empty)
}
