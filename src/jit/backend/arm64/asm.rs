//! 每条 A64 指令固定 32 位。寄存器字段 Rd、Rn、Rm 分别从第 0、5、16 位开始。
use super::Place;
use crate::jit::ir::*;
use Type::*;

pub const SP: u32 = 31;
pub const X: u32 = 1 << 31;
pub fn width(t: Type) -> u32 {
    if t.bytes() == 8 {
        X
    } else {
        0
    }
}
pub fn cond(cc: IntCC) -> u32 {
    use IntCC::*;
    match cc {
        Equal => 0,
        NotEqual => 1,
        UnsignedGreaterThanOrEqual => 2,
        UnsignedLessThan => 3,
        UnsignedGreaterThan => 8,
        UnsignedLessThanOrEqual => 9,
        SignedGreaterThanOrEqual => 10,
        SignedLessThan => 11,
        SignedGreaterThan => 12,
        SignedLessThanOrEqual => 13,
    }
}

#[derive(Default)]
pub struct Asm(pub Vec<u32>);
impl Asm {
    pub fn pos(&self) -> usize {
        self.0.len()
    }
    pub fn emit(&mut self, word: u32) {
        self.0.push(word)
    }
    pub fn rr(&mut self, op: u32, d: u32, a: u32) {
        self.emit(op | (a << 5) | d)
    }
    pub fn rrr(&mut self, op: u32, d: u32, a: u32, b: u32) {
        self.rr(op | (b << 16), d, a)
    }
    pub fn mov(&mut self, d: u32, a: u32) {
        if d != a {
            self.rrr(0xaa000000, d, 31, a)
        }
    }
    pub fn imm(&mut self, d: u32, n: u64) {
        // MOVZ 写首个非零半字，MOVK 补齐其余部分。
        let mut op = 0xd2800000;
        for i in 0..4 {
            let part = ((n >> (i * 16)) & 0xffff) as u32;
            if part != 0 || (i == 0 && n == 0) {
                self.emit(op | (i << 21) | (part << 5) | d);
                op = 0xf2800000;
            }
        }
    }
    pub fn read(&mut self, p: Place, tmp: u32) -> u32 {
        match p {
            Place::Reg(r) => return r,
            Place::Fp(r) => self.rr(0x9e660000, tmp, r), // fmov Xd, Dn
            Place::Imm(n) => self.imm(tmp, n),
            Place::Stack(slot) => self.stack(true, tmp, slot),
            Place::Unused | Place::Flags(_) => unreachable!("undefined operand"),
        }
        tmp
    }
    pub fn write(&mut self, p: Place, r: u32) {
        match p {
            Place::Reg(d) => self.mov(d, r),
            Place::Fp(d) => self.rr(0x9e670000, d, r), // fmov Dd, Xn
            Place::Stack(slot) => self.stack(false, r, slot),
            Place::Unused => (),
            Place::Imm(_) | Place::Flags(_) => unreachable!("invalid destination"),
        }
    }
    pub fn copy(&mut self, src: Place, dst: Place) {
        if src == dst || dst == Place::Unused {
            return;
        }
        if let (Place::Fp(src), Place::Fp(dst)) = (src, dst) {
            self.rr(0x1e604000, dst, src); // fmov Dd, Dn
            return;
        }
        let tmp = if let Place::Reg(d) = dst { d } else { 17 };
        let r = self.read(src, tmp);
        self.write(dst, r);
    }
    // 跳转相当于同时给所有块参数赋值。交换 a、b 等环形依赖时用 x8 保留旧值。
    pub fn parallel(&mut self, mut moves: Vec<(Place, Place)>) {
        moves.retain(|&(src, dst)| src != dst && dst != Place::Unused);
        while !moves.is_empty() {
            if let Some(i) = moves
                .iter()
                .position(|&(_, d)| !moves.iter().any(|&(s, _)| s == d))
            {
                let (src, dst) = moves.swap_remove(i);
                self.copy(src, dst);
            } else {
                let save = moves[0].1;
                self.copy(save, Place::Reg(8));
                for (src, _) in &mut moves {
                    if *src == save {
                        *src = Place::Reg(8)
                    }
                }
            }
        }
    }
    pub fn adjust_sp(&mut self, mut n: usize, sub: bool) {
        while n != 0 {
            let chunk = n.min(4080);
            let op = if sub { 0xd1000000 } else { 0x91000000 };
            self.rr(op | ((chunk as u32) << 10), SP, SP);
            n -= chunk;
        }
    }
    pub fn stack(&mut self, load: bool, r: u32, slot: usize) {
        debug_assert!(slot < 4096);
        let op = if load { 0xf9400000 } else { 0xf9000000 };
        self.rr(op | ((slot as u32) << 10), r, SP);
    }
    // 成对保存/恢复相邻栈槽。STP/LDP 使用带符号的 7 位槽号，大栈帧退回单条访存。
    pub fn saved_regs(&mut self, load: bool, regs: &[u32], slots: usize) {
        for (i, pair) in regs.chunks(2).enumerate() {
            let top = slots - 2 * i - 1;
            if pair.len() == 2 && top <= 64 {
                let op = if load { 0xa9400000 } else { 0xa9000000 };
                self.rr(
                    op | (((top - 1) as u32) << 15) | (pair[0] << 10),
                    pair[1],
                    SP,
                );
            } else {
                for (j, &reg) in pair.iter().enumerate() {
                    self.stack(load, reg, top - j);
                }
            }
        }
    }
    pub fn memory(&mut self, load: bool, t: Type, r: u32, mut base: u32, off: i32) {
        let size = t.bytes();
        let mut scale = 0;
        if off >= 0 && (off as u32).is_multiple_of(size) && off as u32 / size < 4096 {
            scale = off as u32 / size;
        } else {
            self.imm(16, off as u64);
            self.rrr(0x8b000000, 16, base, 16);
            base = 16;
        }
        let op = 0x39000000 | (size.trailing_zeros() << 30) | ((load as u32) << 22);
        self.rr(op | (scale << 10), r, base);
    }
    pub fn branch(
        &mut self,
        pos: usize,
        target: usize,
        conditional: bool,
    ) -> Result<(), &'static str> {
        let delta = target as i64 - pos as i64;
        let bits = if conditional { 19 } else { 26 };
        if !(-(1 << (bits - 1))..(1 << (bits - 1))).contains(&delta) {
            return Err("branch-range");
        }
        self.0[pos] |= ((delta as u32) & ((1 << bits) - 1)) << if conditional { 5 } else { 0 };
        Ok(())
    }
    // 下标增减、按元素大小缩放和短边界比较可以把常量直接放在指令里。
    pub fn immediate(&mut self, op: Op, ty: Type, d: u32, x: u32, k: i64) -> bool {
        let w = width(ty);
        match op {
            Op::Iadd | Op::Isub if k == 0 && w == X => self.mov(d, x),
            // A64 逻辑立即数可以用旋转后的连续 1 表示，覆盖字段掩码和地址对齐。
            Op::Band | Op::Bor | Op::Bxor => {
                let bits = if w == X { 64 } else { 32 };
                let mask = k as u64 & (u64::MAX >> (64 - bits));
                let ones = mask.count_ones();
                let shift = mask.trailing_zeros();
                if ones == 0 || ones == bits || mask >> shift != (1u64 << ones) - 1 {
                    return false;
                }
                let base = match op {
                    Op::Band => 0x12000000,
                    Op::Bor => 0x32000000,
                    _ => 0x52000000,
                };
                let rot = (bits - shift) % bits;
                self.rr(w | (w >> 9) | base | (rot << 16) | ((ones - 1) << 10), d, x);
            }
            Op::Iadd | Op::Isub if k.unsigned_abs() < 4096 => {
                let sub = (op == Op::Isub) ^ (k < 0);
                let base = if sub { 0x51000000 } else { 0x11000000 };
                self.rr(w | base | ((k.unsigned_abs() as u32) << 10), d, x);
            }
            Op::Icmp(cc) if matches!(ty, I32 | I64) && self.compare_imm(w, x, k) => {
                self.cset(d, cond(cc));
            }
            Op::Imul if (k as u64).is_power_of_two() => {
                self.shift(w, d, x, k.trailing_zeros(), true);
            }
            Op::Sshr => {
                // ASR 是 SBFM 的别名，Java 的移位距离只取低 5 或 6 位。
                let last = ty.bits() - 1;
                let shift = (k as u32) & last;
                self.rr(
                    0x13000000 | w | (w >> 9) | (shift << 16) | (last << 10),
                    d,
                    x,
                );
            }
            Op::Ishl | Op::Ushr => {
                self.shift(w, d, x, (k as u32) & (ty.bits() - 1), op == Op::Ishl);
            }
            _ => return false,
        }
        true
    }
    fn shift(&mut self, w: u32, d: u32, x: u32, n: u32, left: bool) {
        // LSL 和 LSR 都是 UBFM 的别名，64 位时同时设置 sf 和 N。
        let last = if w == X { 63 } else { 31 };
        let (r, s) = if left {
            ((last + 1 - n) & last, last - n)
        } else {
            (n, last)
        };
        self.rr(0x53000000 | w | (w >> 9) | (r << 16) | (s << 10), d, x);
    }
    // CMP/CMN 的 12 位常量可左移 12 位。负常量用加法设置同样的条件码。
    pub fn compare_imm(&mut self, w: u32, x: u32, k: i64) -> bool {
        let n = k.unsigned_abs();
        let imm = if n < 4096 {
            (n as u32) << 10
        } else if n < 1 << 24 && n & 4095 == 0 {
            (1 << 22) | ((n as u32 >> 12) << 10)
        } else {
            return false;
        };
        let op = if k < 0 { 0x31000000 } else { 0x71000000 };
        self.rr(w | op | imm, 31, x);
        true
    }
    pub fn compare(&mut self, w: u32, a: u32, b: u32) {
        self.rrr(w | 0x6b000000, 31, a, b)
    }
    pub fn cset(&mut self, r: u32, cc: u32) {
        self.emit(0x1a9f07e0 | ((cc ^ 1) << 12) | r)
    }
    pub fn select(&mut self, w: u32, d: u32, a: u32, b: u32, cc: u32) {
        self.rrr(w | 0x1a800000 | (cc << 12), d, a, b)
    }
    // LDAXR/STLXR 在不支持 LSE 的 ARM64 上也可用。比较失败返回读到的旧值。
    pub fn cas(&mut self, w: u32, ptr: u32, old: u32, new: u32) {
        if crate::cpu::lse() {
            self.mov(16, old);
            // casal 返回原值，成功和失败时都保留 acquire 语义。
            self.rrr(0x88e0fc00 | (w >> 1), new, ptr, 16);
            return;
        }
        self.rr(0x885ffc00 | (w >> 1), 16, ptr);
        self.compare(w, 16, old);
        self.emit(0x54000061); // b.ne clrex
        self.rrr(0x8800fc00 | (w >> 1), new, ptr, 17);
        self.emit(0x35ffff91); // cbnz w17, ldaxr
        self.emit(0xd5033f5f); // clrex
    }
    // byte/short/char 和邻居共享一个原子字。写入失败就重新读整个字，保留其他线程的更新。
    pub fn masked_store(&mut self, ptr: u32, mask: u32, value: u32) {
        self.rr(0x885ffc00, 16, ptr); // ldaxr w16, [ptr]
        self.rrr(0x0a200000, 16, 16, mask); // bic
        self.rrr(0x2a000000, 16, 16, value); // orr
        self.rrr(0x8800fc00, 16, ptr, 17); // stlxr w17, w16, [ptr]
        self.emit(0x35ffff91); // cbnz w17, ldaxr
    }

    pub fn atomic_or(&mut self, ptr: u32, mask: u32) {
        if crate::cpu::lse() {
            // stsetl xMask, [xPtr]，发布对象起始位，无需取回旧值。
            self.rrr(0xf8603000, 31, ptr, mask);
            return;
        }
        self.rr(0xc85ffc00, 16, ptr);
        self.rrr(0xaa000000, 16, 16, mask);
        self.rrr(0xc800fc00, 16, ptr, 17);
        self.emit(0x35ffffb1); // cbnz w17, ldaxr
    }
    // 只有常量、栈槽或跨调用的值需要在计算前转入浮点寄存器。
    fn fp_read(&mut self, src: Place, tmp: u32) -> u32 {
        if let Place::Fp(r) = src {
            return r;
        }
        self.copy(src, Place::Fp(tmp));
        tmp
    }

    // NaN 产生 NZCV=0011，HI 和 HS 成立，GT 和 GE 不成立。
    pub fn float_compare(&mut self, ty: Type, a: Place, b: Place, cc: FloatCC) -> u32 {
        let x = self.fp_read(a, 0);
        let y = self.fp_read(b, 1);
        let fp = if ty == F64 { 1 << 22 } else { 0 };
        self.rrr(0x1e202000 | fp, 0, x, y);
        match cc {
            FloatCC::Equal => 0,
            FloatCC::NotEqual => 1,
            FloatCC::GreaterThan => 12,
            FloatCC::GreaterThanOrEqual => 10,
            FloatCC::UnorderedOrGreaterThan => 8,
            FloatCC::UnorderedOrGreaterThanOrEqual => 2,
        }
    }

    pub fn float(&mut self, op: Op, types: (Type, Type), out: Place, a: Place, b: Option<Place>) {
        let (from, to) = types;
        let fp = if from == F64 { 1 << 22 } else { 0 };
        let dst = if to == F64 { 1 << 22 } else { 0 };
        let d = if let Place::Fp(r) = out { r } else { 0 };
        if op == Op::FromInt {
            let x = self.read(a, 0);
            self.rr(0x1e220000 | width(from) | dst, d, x); // scvtf
        } else {
            let x = self.fp_read(a, 0);
            match op {
                Op::ToInt => {
                    self.rr(0x1e380000 | width(to) | fp, 0, x); // fcvtzs 饱和转换，NaN 转零
                    self.write(out, 0);
                    return;
                }
                Op::FloatWidth => self.rr(if to == F64 { 0x1e22c000 } else { 0x1e624000 }, d, x),
                Op::Sqrt => self.rr(0x1e21c000 | fp, d, x),
                Op::Floor => self.rr(0x1e254000 | fp, d, x),
                Op::Ceil => self.rr(0x1e24c000 | fp, d, x),
                Op::Rint => self.rr(0x1e244000 | fp, d, x),
                Op::Fneg => self.rr(0x1e214000 | fp, d, x),
                _ => {
                    let y = self.fp_read(b.unwrap(), 1);
                    let base = match op {
                        Op::Fadd => 0x1e202800,
                        Op::Fsub => 0x1e203800,
                        Op::Fmul => 0x1e200800,
                        Op::Fdiv => 0x1e201800,
                        _ => unreachable!(),
                    };
                    self.rrr(base | fp, d, x, y);
                }
            }
        }
        self.copy(Place::Fp(d), out);
    }
}
