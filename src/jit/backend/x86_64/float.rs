//! SSE2 标量浮点。输入为原始位，跨调用保存在通用寄存器或栈槽。
use super::*;
impl Asm {
    pub fn float(&mut self, op: Op, from: Type, to: Type) -> Result<(), &'static str> {
        use Op::*;
        let wide = from == F64;
        let prefix = if wide { 0xf2 } else { 0xf3 };
        if op == FromInt {
            self.put(&[if to == F64 { 0xf2 } else { 0xf3 }]);
            self.rr(&[0x0f, 0x2a], from == I64, 0, AX);
        } else {
            self.put(&[0x66]);
            self.rr(&[0x0f, 0x6e], wide, 0, AX);
            self.put(&[0x66]);
            self.rr(&[0x0f, 0x6e], wide, 1, CX);
            match op {
                ToInt => {
                    // cvtt 对越界和 NaN 都返回 MIN。正溢出修正为 MAX，NaN 返回零。
                    self.put(&[prefix]);
                    self.rr(&[0x0f, 0x2c], to == I64, AX, 0);
                    self.imm(CX, 1u64 << (to.bits() - 1));
                    self.rr(&[0x3b], to == I64, AX, CX);
                    let ok = self.jmp(&[0x0f, 0x85]);
                    self.put(&[0x66, 0x0f, 0xef, 0xc9]);
                    if wide {
                        self.put(&[0x66])
                    }
                    self.put(&[0x0f, 0x2e, 0xc1]); // ucomis xmm0,0
                    let nan = self.jmp(&[0x0f, 0x8a]);
                    let neg = self.jmp(&[0x0f, 0x82]);
                    self.rr(&[0xff], to == I64, 1, AX);
                    let end = self.jmp(&[0xe9]);
                    self.here(nan);
                    self.put(&[0x31, 0xc0]);
                    self.here(ok);
                    self.here(neg);
                    self.here(end);
                    return Ok(());
                }
                Fcmp(cc) => {
                    use FloatCC::*;
                    if wide {
                        self.put(&[0x66])
                    }
                    // 交换操作数使无序比较恰好产生所需的 CF/ZF。
                    let swap = matches!(cc, UnorderedOrGreaterThan | UnorderedOrGreaterThanOrEqual);
                    self.put(&[0x0f, 0x2e, if swap { 0xc8 } else { 0xc1 }]);
                    self.set(match cc {
                        Equal => 4,
                        NotEqual => 5,
                        GreaterThan => 7,
                        GreaterThanOrEqual => 3,
                        UnorderedOrGreaterThan => 2,
                        UnorderedOrGreaterThanOrEqual => 6,
                    });
                    if matches!(cc, Equal | NotEqual) {
                        self.put(if cc == Equal {
                            &[0x0f, 0x9b, 0xc1, 0x20, 0xc8]
                        } else {
                            &[0x0f, 0x9a, 0xc1, 0x08, 0xc8]
                        });
                    }
                    return Ok(());
                }
                Floor | Ceil | Rint => {
                    if !std::is_x86_feature_detected!("sse4.1") {
                        return Err("sse4.1-round");
                    }
                    self.put(&[
                        0x66,
                        0x0f,
                        0x3a,
                        if wide { 0x0b } else { 0x0a },
                        0xc0,
                        match op {
                            Floor => 9,
                            Ceil => 10,
                            _ => 8,
                        },
                    ]);
                }
                Sqrt | FloatWidth => {
                    self.put(&[prefix, 0x0f, if op == Sqrt { 0x51 } else { 0x5a }, 0xc0])
                }
                Fadd | Fsub | Fmul | Fdiv => self.put(&[
                    prefix,
                    0x0f,
                    match op {
                        Fadd => 0x58,
                        Fsub => 0x5c,
                        Fmul => 0x59,
                        _ => 0x5e,
                    },
                    0xc1,
                ]),
                _ => unreachable!(),
            }
        }
        self.put(&[0x66]);
        self.rr(&[0x0f, 0x7e], to == F64, 0, AX);
        Ok(())
    }
}
