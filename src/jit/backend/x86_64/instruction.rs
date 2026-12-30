use super::*;
impl Asm {
    pub fn instruction(
        &mut self,
        f: &Function,
        alloc: &Allocation,
        n: &Node,
    ) -> Result<(), &'static str> {
        use Op::*;
        let loc = &alloc.places;
        let from = n.args.first().map_or(I64, |&v| f.value_type(v));
        let to = n.results.first().map_or(from, |&v| f.value_type(v));
        let dst = n.results.first().map_or(Place::Unused, |&v| loc[v]);
        if dst == Place::Unused
            && !n.results.is_empty()
            && !matches!(n.op, AtomicLoad | AtomicCas | GcFlag)
        {
            return Ok(());
        }
        for (&v, r) in n.args.iter().zip([AX, CX, DX]) {
            self.read(loc[v], r)
        }
        let w = to.bytes() == 8;
        match n.op {
            Iadd | Isub | Band | Bor | Bxor => self.rr(
                &[match n.op {
                    Iadd => 3,
                    Isub => 0x2b,
                    Band => 0x23,
                    Bor => 0x0b,
                    _ => 0x33,
                }],
                w,
                AX,
                CX,
            ),
            Imul => self.rr(&[0x0f, 0xaf], w, AX, CX),
            IaddScaled(s) => {
                if f.value_type(n.args[1]) == I32 {
                    self.put(&[0x89, 0xc9])
                }
                if s != 0 {
                    self.put(&[0x48, 0xc1, 0xe1, s])
                }
                self.put(&[0x48, 0x01, 0xc8])
            }
            Ineg => self.rr(&[0xf7], w, 3, AX),
            Iabs => {
                self.mov(CX, AX);
                self.rr(&[0xf7], w, 3, AX);
                self.rr(&[0x0f, 0x48], w, AX, CX)
            }
            Clz | BitCount => self.count(from == I64, n.op == Clz),
            ReverseBits | ReverseBytes => self.reverse(w, n.op == ReverseBits),
            RotateRight | Ishl | Ushr | Sshr => self.rr(
                &[0xd3],
                w,
                match n.op {
                    RotateRight => 1,
                    Ishl => 4,
                    Ushr => 5,
                    _ => 7,
                },
                AX,
            ),
            Sdiv | Udiv | Srem => self.divide(w, n.op),
            Smin | Smax | Umin | Umax => {
                self.rr(&[0x3b], w, AX, CX);
                self.rr(
                    &[
                        0x0f,
                        match n.op {
                            Smin => 0x4f,
                            Smax => 0x4c,
                            Umin => 0x47,
                            _ => 0x42,
                        },
                    ],
                    w,
                    AX,
                    CX,
                )
            }
            Icmp(cc) => {
                self.rr(&[0x3b], from == I64, AX, CX);
                if !matches!(dst, Place::Flags(_)) {
                    self.set(arithmetic::condition(cc))
                }
            }
            Select => {
                self.rr(&[0x85], from == I64, AX, AX);
                self.rr(&[0x0f, 0x44], w, CX, DX);
                self.mov(AX, CX);
            }
            Ireduce | Sextend | Uextend => self.convert(n.op == Sextend, from, to),
            Bitcast => {}
            Fneg => {
                self.imm(CX, 1u64 << (to.bits() - 1));
                self.rr(&[0x33], w, AX, CX)
            }
            Fadd | Fsub | Fmul | Fdiv | Fcmp(_) | Sqrt | Floor | Ceil | Rint | FromInt | ToInt
            | FloatWidth => self.float(n.op, from, to)?,
            Load(off, _) => self.load(to, AX, AX, off),
            Load16(off) => self.load(I16, AX, AX, off),
            LoadIndexed => {
                if f.value_type(n.args[1]) == I32 {
                    self.put(&[0x89, 0xc9])
                }
                self.put(&[0x8b, 0x04, 0x88])
            }
            Store(off) => self.store(from, AX, CX, off),
            Store16(off) => self.store(I16, AX, CX, off),
            AtomicLoad | GcFlag => self.load(to, AX, AX, 0),
            AtomicStore => self.mem(&[0x87], from.bytes() == 8, AX, CX, 0), // xchg
            StartBit => self.put(&[0x48, 0x8b, 0x00, 0x48, 0xd3, 0xe8, 0x83, 0xe0, 1]),
            AtomicCas => self.cas(w),
            AtomicMaskedStore => self.masked(),
            AtomicOr => self.put(&[0xf0, 0x48, 0x09, 0x08]),
            Fence => self.put(&[0x0f, 0xae, 0xf0]),
            Read(i) => self.load(I64, AX, SP, ((alloc.locals + i) * 8) as i32),
            Write(i) => self.store(I64, AX, SP, ((alloc.locals + i) * 8) as i32),
            _ => return Err("x64-instruction"),
        }
        if !matches!(dst, Place::Flags(_)) {
            self.copy(dst, Place::Reg(AX))
        }
        Ok(())
    }
}
