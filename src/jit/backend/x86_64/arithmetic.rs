//! 整数操作使用 rax、rcx、rdx 作临时寄存器，避免除法和移位破坏活跃值。
use super::*;
pub fn condition(cc: IntCC) -> u8 {
    use IntCC::*;
    match cc {
        Equal => 4,
        NotEqual => 5,
        SignedLessThan => 12,
        SignedGreaterThanOrEqual => 13,
        SignedGreaterThan => 15,
        SignedLessThanOrEqual => 14,
        UnsignedGreaterThanOrEqual => 3,
        UnsignedLessThan => 2,
        UnsignedGreaterThan => 7,
        UnsignedLessThanOrEqual => 6,
    }
}
impl Asm {
    pub fn divide(&mut self, wide: bool, op: Op) {
        // 除零交给字节码的 guard。单独处理 MIN / -1，防止触发 x86 的 #DE。
        if op == Op::Udiv {
            self.put(&[0x31, 0xd2]);
            self.rr(&[0xf7], wide, 6, CX);
            return;
        }
        self.rr(&[0x83], wide, 7, CX);
        self.put(&[0xff]);
        let normal = self.jmp(&[0x0f, 0x85]);
        if op == Op::Srem {
            self.put(&[0x31, 0xc0])
        } else {
            self.rr(&[0xf7], wide, 3, AX)
        }
        let end = self.jmp(&[0xe9]);
        self.here(normal);
        if wide {
            self.put(&[0x48])
        }
        self.put(&[0x99]); // cdq/cqo
        self.rr(&[0xf7], wide, 7, CX);
        if op == Op::Srem {
            self.mov(AX, DX)
        }
        self.here(end);
    }
    pub fn reverse(&mut self, wide: bool, bits: bool) {
        if bits {
            for (n, mask) in [
                (1, 0x5555555555555555),
                (2, 0x3333333333333333),
                (4, 0x0f0f0f0f0f0f0f0f),
            ] {
                self.mov(CX, AX);
                self.imm(DX, mask);
                self.rr(&[0xc1], wide, 5, AX);
                self.put(&[n]);
                self.rr(&[0x23], wide, AX, DX);
                self.rr(&[0x23], wide, CX, DX);
                self.rr(&[0xc1], wide, 4, CX);
                self.put(&[n]);
                self.rr(&[0x0b], wide, AX, CX);
            }
        }
        self.rex(wide, 0, 0);
        self.put(&[0x0f, 0xc8]);
    }
    pub fn count(&mut self, wide: bool, zeros: bool) {
        if zeros && crate::cpu::features().lzcnt {
            self.put(&[0xf3]);
            self.rr(&[0x0f, 0xbd], wide, AX, AX);
        } else if zeros {
            self.rr(&[0x0f, 0xbd], wide, AX, AX); // bsr
            let nonzero = self.jmp(&[0x0f, 0x85]);
            self.imm(AX, u64::MAX);
            self.here(nonzero);
            self.put(&[0x89, 0xc1]);
            self.imm(AX, if wide { 63 } else { 31 });
            self.put(&[0x29, 0xc8]);
        } else if crate::cpu::features().popcnt {
            self.put(&[0xf3]);
            self.rr(&[0x0f, 0xb8], wide, AX, AX);
        } else {
            self.put(&[0x31, 0xc9]);
            let again = self.pos();
            self.rr(&[0x85], wide, AX, AX);
            let stop = self.jmp(&[0x0f, 0x84]);
            self.mem(&[0x8d], wide, DX, AX, -1);
            self.rr(&[0x23], wide, AX, DX);
            self.put(&[0xff, 0xc1]);
            let back = self.jmp(&[0xe9]);
            self.patch(back, again);
            self.here(stop);
            self.mov(AX, CX);
        }
    }
    pub fn convert(&mut self, signed: bool, from: Type, to: Type) {
        let bits = from.bits().min(to.bits());
        let wide = to.bytes() == 8;
        match (bits, signed) {
            (8, true) => self.rr(&[0x0f, 0xbe], wide, AX, AX),
            (16, true) => self.rr(&[0x0f, 0xbf], wide, AX, AX),
            (8, false) => self.rr(&[0x0f, 0xb6], wide, AX, AX),
            (16, false) => self.rr(&[0x0f, 0xb7], wide, AX, AX),
            (32, true) if wide => self.put(&[0x48, 0x63, 0xc0]),
            (32, _) => self.put(&[0x89, 0xc0]),
            _ => {}
        }
    }
}
