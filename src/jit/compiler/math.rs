use super::*;
// ARM64 没有浮点取余指令。通过整数 ABI 传原始位，保留 -0 和无穷的语义。
extern "C" fn frem(a: u64, b: u64) -> u64 {
    u64::from((f32::from_bits(a as u32) % f32::from_bits(b as u32)).to_bits())
}

extern "C" fn drem(a: u64, b: u64) -> u64 {
    (f64::from_bits(a) % f64::from_bits(b)).to_bits()
}

// Java 有符号除法向零取整，负被除数先加上 2^k - 1 再右移。
pub(super) fn divide(f: &mut Function, a: Value, b: Value, rem: bool) -> Value {
    let Some(divisor) = f.constant(b).filter(|v| v.unsigned_abs().is_power_of_two()) else {
        return if rem { f.srem(a, b) } else { f.sdiv(a, b) };
    };
    let ty = f.value_type(a);
    let shift = divisor.trailing_zeros();
    if shift == 0 {
        return if rem {
            f.iconst(ty, 0)
        } else if divisor < 0 {
            f.ineg(a)
        } else {
            a
        };
    }
    let sign_bit = f.iconst(ty, i64::from(ty.bits() - 1));
    let sign = f.sshr(a, sign_bit);
    let bias = f.ushr_imm(sign, i64::from(ty.bits() - shift));
    let adjusted = f.iadd(a, bias);
    if rem {
        let low = f.band_imm(adjusted, (divisor.unsigned_abs() - 1) as i64);
        return f.isub(low, bias);
    }
    let distance = f.iconst(ty, i64::from(shift));
    let q = f.sshr(adjusted, distance);
    if divisor < 0 {
        f.ineg(q)
    } else {
        q
    }
}

pub(super) fn math(
    f: &mut Function,
    r: &mut Registers,
    ins: &Instruction,
    out: &mut Output,
) -> Option<()> {
    let op = ins.op;
    let k = if op >= 0x78 {
        if op.is_multiple_of(2) {
            Int
        } else {
            Long
        }
    } else {
        [Int, Long, Float, Double][(op % 4) as usize]
    };
    if (0x74..=0x77).contains(&op) {
        let v = r.pop(k)?;
        let neg = if matches!(k, Float | Double) {
            f.fneg(v)
        } else {
            f.ineg(v)
        };
        r.stack.push(Reg(k, neg));
        return Some(());
    }
    if matches!(op, 0x6c | 0x6d | 0x70 | 0x71) {
        let b = r.stack.last()?.0;
        if b != k {
            return None;
        }
        let rhs = r.stack.last()?.1;
        if f.constant(rhs).is_none_or(|value| value == 0) {
            let nonzero = f.icmp_imm(IntCC::NotEqual, rhs, 0);
            out.guard(f, nonzero, r, ins.pc);
        }
    }
    let b = r.pop(if (0x78..=0x7d).contains(&op) { Int } else { k })?;
    let a = r.pop(k)?;
    let v = match op {
        0x60 | 0x61 => f.iadd(a, b),
        0x62 | 0x63 => f.fadd(a, b),
        0x64 | 0x65 => f.isub(a, b),
        0x66 | 0x67 => f.fsub(a, b),
        0x68 | 0x69 => f.imul(a, b),
        0x6a | 0x6b => f.fmul(a, b),
        0x6e | 0x6f => f.fdiv(a, b),
        0x6c | 0x6d | 0x70 | 0x71 => divide(f, a, b, op >= 0x70),
        0x72 | 0x73 => {
            let helper = if op == 0x72 {
                frem as *const ()
            } else {
                drem as *const ()
            };
            let args = [(I64, bits(f, Reg(k, a))), (I64, bits(f, Reg(k, b)))];
            let value = abi::helper(f, helper as usize, &args, I64);
            from_bits(f, value, k).1
        }
        0x78 | 0x79 => f.ishl(a, b),
        0x7a | 0x7b => f.sshr(a, b),
        0x7c | 0x7d => f.ushr(a, b),
        0x7e | 0x7f => f.band(a, b),
        0x80 | 0x81 => f.bor(a, b),
        0x82 | 0x83 => f.bxor(a, b),
        _ => return None,
    };
    r.stack.push(Reg(k, v));
    Some(())
}

pub(super) fn convert(f: &mut Function, r: &mut Registers, op: u8) -> Option<()> {
    let (k, v) = match op {
        0x85 => (Long, f.sextend(I64, r.pop(Int)?)),
        0x88 => (Int, f.ireduce(I32, r.pop(Long)?)),
        0x86 | 0x89 => (
            Float,
            f.fcvt_from_sint(F32, r.pop(if op == 0x86 { Int } else { Long })?),
        ),
        0x87 | 0x8a => (
            Double,
            f.fcvt_from_sint(F64, r.pop(if op == 0x87 { Int } else { Long })?),
        ),
        0x8b | 0x8e => (
            Int,
            f.fcvt_to_sint_sat(I32, r.pop(if op == 0x8b { Float } else { Double })?),
        ),
        0x8c | 0x8f => (
            Long,
            f.fcvt_to_sint_sat(I64, r.pop(if op == 0x8c { Float } else { Double })?),
        ),
        0x8d => (Double, f.fpromote(F64, r.pop(Float)?)),
        0x90 => (Float, f.fdemote(F32, r.pop(Double)?)),
        0x91..=0x93 => {
            let x = f.ireduce(if op == 0x91 { I8 } else { I16 }, r.pop(Int)?);
            (
                Int,
                if op == 0x92 {
                    f.uextend(I32, x)
                } else {
                    f.sextend(I32, x)
                },
            )
        }
        0x94..=0x98 => {
            let k = match op {
                0x94 => Long,
                0x95 | 0x96 => Float,
                _ => Double,
            };
            let b = r.pop(k)?;
            let a = r.pop(k)?;
            let (eq, gt) = if k == Long {
                (
                    f.icmp(IntCC::Equal, a, b),
                    f.icmp(IntCC::SignedGreaterThan, a, b),
                )
            } else {
                let gt = if op == 0x96 || op == 0x98 {
                    FloatCC::UnorderedOrGreaterThan
                } else {
                    FloatCC::GreaterThan
                };
                (f.fcmp(FloatCC::Equal, a, b), f.fcmp(gt, a, b))
            };
            let zero = f.iconst(I32, 0);
            let one = f.iconst(I32, 1);
            let neg = f.iconst(I32, -1);
            let sign = f.select(gt, one, neg);
            (Int, f.select(eq, zero, sign))
        }
        _ => return None,
    };
    r.stack.push(Reg(k, v));
    Some(())
}
