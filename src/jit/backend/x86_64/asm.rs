//! x86-64 指令编码。内部汇编接口以目标寄存器在前，ModRM 的顺序按手册单独指定。
use super::*;

#[derive(Default)]
pub(super) struct Asm(pub Vec<u8>);

impl Asm {
    pub fn pos(&self) -> usize {
        self.0.len()
    }
    pub fn put(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
    pub fn rex(&mut self, wide: bool, reg: u32, base: u32) {
        let bits = 0x40 | (u8::from(wide) << 3) | ((reg as u8 >> 3) << 2) | (base as u8 >> 3);
        if bits != 0x40 {
            self.0.push(bits)
        }
    }
    pub fn rr(&mut self, op: &[u8], wide: bool, reg: u32, rm: u32) {
        self.rex(wide, reg, rm);
        self.put(op);
        self.0.push(0xc0 | ((reg as u8 & 7) << 3) | (rm as u8 & 7));
    }
    pub fn mov(&mut self, d: u32, s: u32) {
        if d != s {
            self.rr(&[0x8b], true, d, s)
        }
    }
    pub fn imm(&mut self, d: u32, n: u64) {
        let wide = n > u32::MAX as u64;
        self.rex(wide, 0, d);
        self.0.push(0xb8 + (d as u8 & 7));
        self.put(&n.to_le_bytes()[..if wide { 8 } else { 4 }]);
    }
    // SIB 只用于 rsp/r12 作为基址的情况。
    pub fn mem(&mut self, op: &[u8], wide: bool, reg: u32, base: u32, off: i32) {
        self.rex(wide, reg, base);
        self.put(op);
        let mode = if off == 0 && base & 7 != 5 {
            0
        } else if i8::try_from(off).is_ok() {
            1
        } else {
            2
        };
        self.0
            .push((mode << 6) | ((reg as u8 & 7) << 3) | (base as u8 & 7));
        if base & 7 == 4 {
            self.0.push(0x24)
        }
        match mode {
            1 => self.0.push(off as u8),
            2 => self.put(&off.to_le_bytes()),
            _ => {}
        }
    }
    pub fn load(&mut self, ty: Type, d: u32, base: u32, off: i32) {
        match ty {
            I8 => self.mem(&[0x0f, 0xb6], false, d, base, off),
            I16 => self.mem(&[0x0f, 0xb7], false, d, base, off),
            _ => self.mem(&[0x8b], ty.bytes() == 8, d, base, off),
        }
    }
    pub fn store(&mut self, ty: Type, src: u32, base: u32, off: i32) {
        if ty == I16 {
            self.put(&[0x66])
        }
        if ty == I8 && (4..8).contains(&src) && base < 8 {
            self.put(&[0x40])
        }
        self.mem(
            &[if ty == I8 { 0x88 } else { 0x89 }],
            ty.bytes() == 8,
            src,
            base,
            off,
        )
    }
    pub fn copy(&mut self, dst: Place, src: Place) {
        use Place::*;
        if src == dst || dst == Unused {
            return;
        }
        // rax 不参与分配。作为中转时不破坏返回值的第二个寄存器 rdx。
        let d = if let Reg(d) = dst { d } else { AX };
        match src {
            Reg(r) => self.mov(d, r),
            Imm(k) => self.imm(d, k),
            Stack(i) => self.load(I64, d, SP, (8 * i) as i32),
            Fp(r) => {
                self.put(&[0x66]);
                self.rr(&[0x0f, 0x7e], true, r, d)
            }
            _ => unreachable!("missing source"),
        }
        match dst {
            Reg(_) => (),
            Stack(i) => self.store(I64, d, SP, (8 * i) as i32),
            Fp(r) => {
                self.put(&[0x66]);
                self.rr(&[0x0f, 0x6e], true, r, d)
            }
            _ => unreachable!("invalid destination"),
        }
    }
    pub fn read(&mut self, p: Place, d: u32) {
        self.copy(Place::Reg(d), p)
    }
    pub fn jmp(&mut self, op: &[u8]) -> usize {
        self.put(op);
        let addr = self.pos();
        self.put(&[0; 4]);
        addr
    }
    pub fn patch(&mut self, at: usize, target: usize) {
        // 整个代码缓存限制在 64 MiB，函数内 rel32 可达。
        let delta = i32::try_from(target as i64 - at as i64 - 4).expect("rel32 overflow");
        self.0[at..at + 4].copy_from_slice(&delta.to_le_bytes())
    }
    pub fn here(&mut self, at: usize) {
        self.patch(at, self.pos())
    }
    pub fn set(&mut self, cc: u8) {
        self.put(&[0x0f, 0x90 + cc, 0xc0, 0x0f, 0xb6, 0xc0]); // setcc al ; movzx eax,al
    }
    pub fn edge(&mut self, f: &Function, loc: &[Place], edge: &BlockCall) {
        let mut moves: Vec<_> = edge
            .args
            .iter()
            .zip(f.block_params(edge.block))
            .map(|(&src, &dst)| (loc[dst], loc[src]))
            .filter(|&(d, s)| d != s && d != Place::Unused)
            .collect();
        while !moves.is_empty() {
            if let Some(i) = moves
                .iter()
                .position(|&(d, _)| !moves.iter().any(|&(_, s)| s == d))
            {
                let (d, s) = moves.swap_remove(i);
                self.copy(d, s)
            } else {
                let old = moves[0].0;
                self.read(old, 8);
                for (_, s) in &mut moves {
                    if *s == old {
                        *s = Place::Reg(8)
                    }
                }
            }
        }
    }
}
