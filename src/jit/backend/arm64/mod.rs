//! AArch64 后端。一个方法、多个独立循环和入口适配器共享一份只读可执行映射。
mod asm;
use super::*;
use alloc::{Allocation, Place};
use asm::{cond, width, Asm, SP};

pub const SUPPORTED: bool = cfg!(all(
    target_arch = "aarch64",
    target_endian = "little",
    any(target_os = "macos", target_os = "linux")
));

struct Generator {
    asm: Asm,
    body: usize,
    kernels: Vec<usize>,
}

pub fn compile(
    body: &Function,
    kernels: &[Function],
    adapter: Option<&Function>,
    recursive: bool,
) -> Result<(CodeMemory, Entry, Option<usize>, usize), &'static str> {
    let mut g = Generator {
        asm: Asm::default(),
        body: 0,
        kernels: Vec::with_capacity(kernels.len()),
    };
    for f in kernels {
        let start = g.emit_function(f)?;
        g.kernels.push(start);
    }
    // 跨方法入口的 x2 指向 Runtime，调用者已扣掉当前层。将剩余深度补到最后一个参数。
    // 自调用和解释器适配器直接进入 body。若深度需要栈传参，仅保留适配器入口。
    let direct = g.asm.pos();
    let can_link = !recursive || body.params.len() <= 8;
    if recursive && can_link {
        let depth = body.params.len() as u32 - 1;
        let links = std::mem::offset_of!(crate::jit::Runtime, links_left) as i32;
        g.asm.memory(true, I64, depth, 2, links);
    }
    g.body = g.asm.pos();
    g.emit_function(body)?;
    let start = if let Some(f) = adapter {
        g.emit_function(f)?
    } else {
        g.body
    };
    let size = g.asm.pos() * 4;
    // SAFETY: A64 指令小端排列，按字节借用完整指令缓冲，发布时复制。
    let bytes = unsafe { std::slice::from_raw_parts(g.asm.0.as_ptr().cast::<u8>(), size) };
    let memory = CodeMemory::publish(bytes, vec![])?;
    // SAFETY: 普通入口和适配器均以 x0..x2 接收 slots、heap、runtime，在 w0 返回退出编号。
    // 只有发布成功后才生成函数指针。Compiled 持有映射，覆盖所有直接和间接调用。
    let entry = unsafe { std::mem::transmute::<usize, Entry>(memory.base + start * 4) };
    let typed = adapter
        .filter(|_| can_link)
        .map(|_| memory.base + direct * 4);
    Ok((memory, entry, typed, size))
}

// 内部入口用 x0..x7 和栈上连续的 8 字节槽传递原始位。Rust 辅助函数仅用整数寄存器。
fn argument(n: usize, stack: usize) -> Place {
    if n < 8 {
        Place::Reg(n as u32)
    } else {
        Place::Stack(stack + n - 8)
    }
}

impl Generator {
    fn frame(&mut self, alloc: &Allocation, enter: bool) {
        let a = &mut self.asm;
        let bytes = alloc.frame - if alloc.calls { 16 } else { 0 };
        if enter {
            if alloc.calls {
                a.emit(0xa9bf7bfd); // stp x29,x30,[sp,#-16]!
                a.rr(0x91000000, 29, SP);
            }
            a.adjust_sp(bytes, true);
        }
        a.saved_regs(!enter, &alloc.saved, bytes / 8);
        if !enter {
            a.adjust_sp(bytes, false);
            if alloc.calls {
                a.emit(0xa8c17bfd);
            } // ldp x29,x30,[sp],#16
            a.emit(0xd65f03c0); // ret
        }
    }

    fn emit_function(&mut self, f: &Function) -> Result<usize, &'static str> {
        let start = self.asm.pos();
        let alloc = Allocation::new(f)?;
        let loc = &alloc.places;
        self.frame(&alloc, true);
        for (n, &v) in f.block_params(alloc.order[0]).iter().enumerate() {
            self.asm.copy(argument(n, alloc.frame / 8), loc[v]);
        }
        let mut labels = vec![0; f.blocks.len()];
        let mut jumps = vec![];
        for (index, &b) in alloc.order.iter().enumerate() {
            labels[b] = self.asm.pos();
            let next = alloc.order.get(index + 1).copied();
            for i in f.block_insts(b) {
                let node = &f.insts[i];
                match node.op {
                    Op::JumpTable => {
                        // 入口已完成无符号范围检查。每项是一个可重定位的 b 指令。
                        let index = self.asm.read(loc[node.args[0]], 0);
                        self.asm.emit(0x10000070); // adr x16, .+12
                        self.asm.emit(0x8b204a10 | (index << 16)); // add x16, x16, wIndex, uxtw #2
                        self.asm.emit(0xd61f0200); // br x16
                        let table = self.asm.pos();
                        for _ in &node.edges {
                            self.asm.emit(0x14000000);
                        }
                        for (n, edge) in node.edges.iter().enumerate() {
                            let start = self.asm.pos();
                            self.edge(f, loc, edge);
                            if self.asm.pos() == start {
                                jumps.push((table + n, edge.block, false));
                            } else {
                                self.asm.branch(table + n, start, false)?;
                                jumps.push((self.asm.pos(), edge.block, false));
                                self.asm.emit(0x14000000);
                            }
                        }
                    }
                    Op::Jump | Op::Brif => {
                        let edges = &node.edges;
                        let mut skip = None;
                        if let [yes, no] = edges.as_slice() {
                            let test = node.args[0];
                            let (on_false, on_true) = self.branch_pair(f, loc, test);
                            let direct = |edge: &BlockCall| {
                                edge.args.iter().zip(f.block_params(edge.block)).all(
                                    |(&src, &dst)| {
                                        loc[src] == loc[dst] || loc[dst] == Place::Unused
                                    },
                                )
                            };
                            if direct(no) && next == Some(yes.block) {
                                jumps.push((self.asm.pos(), no.block, true));
                                self.asm.emit(on_false);
                                self.edge(f, loc, yes);
                                continue;
                            }
                            if direct(yes) {
                                jumps.push((self.asm.pos(), yes.block, true));
                                self.asm.emit(on_true);
                            } else {
                                skip = Some(self.asm.pos());
                                self.asm.emit(on_false);
                                self.edge(f, loc, yes);
                                jumps.push((self.asm.pos(), yes.block, false));
                                self.asm.emit(0x14000000);
                            }
                        }
                        if let Some(at) = skip {
                            self.asm.branch(at, self.asm.pos(), true)?
                        }
                        let edge = edges.last().unwrap();
                        self.edge(f, loc, edge);
                        if next != Some(edge.block) {
                            jumps.push((self.asm.pos(), edge.block, false));
                            self.asm.emit(0x14000000);
                        }
                    }
                    Op::Return => {
                        for (n, &v) in node.args.iter().enumerate() {
                            self.asm.copy(loc[v], Place::Reg(n as u32));
                        }
                        self.frame(&alloc, false);
                    }
                    Op::Call(_) | Op::Indirect | Op::JavaCall => {
                        let indirect = matches!(node.op, Op::Indirect | Op::JavaCall);
                        for (n, &v) in node.args[usize::from(indirect)..].iter().enumerate() {
                            self.asm.copy(loc[v], argument(n, 0));
                        }
                        if let Op::Call(target) = node.op {
                            let dst = match target {
                                Target::Kernel(index) => {
                                    *self.kernels.get(index).ok_or("missing-loop")?
                                }
                                Target::Body => self.body,
                            };
                            let at = self.asm.pos();
                            self.asm.emit(0x94000000); // bl
                            self.asm.branch(at, dst, false)?;
                        } else {
                            let r = self.asm.read(loc[node.args[0]], 16);
                            self.asm.rr(0xd63f0000, 0, r); // blr
                        }
                        for (n, &v) in node.results.iter().enumerate() {
                            self.asm.write(loc[v], n as u32);
                        }
                    }
                    Op::Iconst(_) => (), // 用到常量时才装入寄存器
                    _ => self.instruction(f, &alloc, node),
                }
            }
        }
        for (at, target, conditional) in jumps {
            self.asm.branch(at, labels[target], conditional)?
        }
        Ok(start)
    }

    // 比较紧接跳转时直接使用条件码，省去 cset 和布尔值的寄存器。
    fn branch_pair(&mut self, f: &Function, loc: &[Place], test: Value) -> (u32, u32) {
        let cbz = |w, r| (w | 0x34000000 | r, w | 0x35000000 | r);
        let Place::Flags(i) = loc[test] else {
            return cbz(width(f.value_type(test)), self.asm.read(loc[test], 0));
        };
        let cmp = &f.insts[i];
        let (lhs, rhs) = (cmp.args[0], cmp.args[1]);
        if let Op::Fcmp(cc) = cmp.op {
            let cc = self
                .asm
                .float_compare(f.value_type(lhs), loc[lhs], loc[rhs], cc);
            return (0x54000000 | (cc ^ 1), 0x54000000 | cc);
        }
        let Op::Icmp(cc) = cmp.op else { unreachable!() };
        let x = self.asm.read(loc[lhs], 0);
        let w = width(f.value_type(lhs));
        let cc = cond(cc);
        match loc[rhs] {
            Place::Imm(0) if cc <= 1 => {
                let (zero, nonzero) = cbz(w, x);
                return if cc == 0 {
                    (nonzero, zero)
                } else {
                    (zero, nonzero)
                };
            }
            Place::Imm(k)
                if self
                    .asm
                    .compare_imm(w, x, if w == 0 { k as i32 as i64 } else { k as i64 }) => {}
            other => {
                let y = self.asm.read(other, 1);
                self.asm.compare(w, x, y);
            }
        }
        (0x54000000 | (cc ^ 1), 0x54000000 | cc)
    }

    fn edge(&mut self, f: &Function, loc: &[Place], edge: &BlockCall) {
        let moves = edge
            .args
            .iter()
            .zip(f.block_params(edge.block))
            .map(|(&src, &dst)| (loc[src], loc[dst]))
            .collect();
        self.asm.parallel(moves);
    }

    fn instruction(&mut self, f: &Function, alloc: &Allocation, node: &Node) {
        use Op::*;
        let a = &mut self.asm;
        let loc = &alloc.places;
        let from = node.args.first().map_or(I64, |&v| f.value_type(v));
        let to = node.results.first().map_or(from, |&v| f.value_type(v));
        let out = node.results.first().map_or(Place::Unused, |&v| loc[v]);
        if matches!(out, Place::Flags(_)) {
            return;
        }
        // 边界检查合并后可能留下无用的纯计算。原子读取即使结果不用也必须执行。
        if out == Place::Unused
            && !node.results.is_empty()
            && !matches!(node.op, AtomicLoad | GcFlag | AtomicCas)
        {
            return;
        }
        if let Fcmp(cc) = node.op {
            let cc = a.float_compare(from, loc[node.args[0]], loc[node.args[1]], cc);
            a.cset(0, cc);
            a.write(out, 0);
            return;
        }
        if matches!(
            node.op,
            Fadd | Fsub
                | Fmul
                | Fdiv
                | Fneg
                | Sqrt
                | Floor
                | Ceil
                | Rint
                | FromInt
                | ToInt
                | FloatWidth
        ) {
            a.float(
                node.op,
                (from, to),
                out,
                loc[node.args[0]],
                node.args.get(1).map(|&v| loc[v]),
            );
            return;
        }
        if node.op == Bitcast {
            a.copy(loc[node.args[0]], out);
            return;
        }
        let d = if let Place::Reg(r) = out { r } else { 3 };
        let w = width(to);
        let mut src = [0; 3];
        for (n, &v) in node.args.iter().enumerate() {
            if n == 1 {
                if let Some(k) = f.constant(v) {
                    if a.immediate(node.op, from, d, src[0], k) {
                        a.write(out, d);
                        return;
                    }
                }
            }
            src[n] = a.read(loc[v], n as u32)
        }
        let [x, y, z] = src;
        match node.op {
            Iadd => a.rrr(w | 0x0b000000, d, x, y),
            IaddScaled(shift) => {
                // add xd, xn, wm, uxtw #shift 或 add xd, xn, xm, lsl #shift
                let base = if f.value_type(node.args[1]) == I32 {
                    0x8b204000
                } else {
                    0x8b000000
                };
                a.rrr(base | (u32::from(shift) << 10), d, x, y);
            }
            Isub => a.rrr(w | 0x4b000000, d, x, y),
            Imul => a.rrr(w | 0x1b007c00, d, x, y),
            Ineg => a.rrr(w | 0x4b000000, d, 31, x),
            Clz => a.rr(w | 0x5ac01000, d, x),
            ReverseBits => a.rr(w | 0x5ac00000, d, x),
            ReverseBytes => a.rr(if to == I32 { 0x5ac00800 } else { 0xdac00c00 }, d, x),
            RotateRight => a.rrr(w | 0x1ac02c00, d, x, y),
            BitCount => {
                // FMOV S0 清零高半字。CNT 对每个字节计数，再把八个结果求和。
                a.rr(if from == I32 { 0x1e270000 } else { 0x9e670000 }, 0, x);
                a.emit(0x0e205800); // cnt v0.8b, v0.8b
                a.emit(0x0e31b800); // addv b0, v0.8b
                a.rr(0x0e013c00, d, 0); // umov wd, v0.b[0]
            }
            Iabs => {
                a.compare(w, x, 31);
                a.rrr(w | 0x5a805400, d, x, x);
            }
            Udiv => a.rrr(w | 0x1ac00800, d, x, y),
            Sdiv => a.rrr(w | 0x1ac00c00, d, x, y),
            Srem => {
                a.rrr(w | 0x1ac00c00, 16, x, y);
                a.rrr(w | 0x1b008000 | (x << 10), d, 16, y);
            }
            Band => a.rrr(w | 0x0a000000, d, x, y),
            Bor => a.rrr(w | 0x2a000000, d, x, y),
            Bxor => a.rrr(w | 0x4a000000, d, x, y),
            Ishl => a.rrr(w | 0x1ac02000, d, x, y),
            Ushr => a.rrr(w | 0x1ac02400, d, x, y),
            Sshr => a.rrr(w | 0x1ac02800, d, x, y),
            Smin | Smax | Umin | Umax => {
                a.compare(w, x, y);
                let cc = match node.op {
                    Smin => 11,
                    Smax => 12,
                    Umin => 3,
                    _ => 8,
                };
                a.select(w, d, x, y, cc);
            }
            Icmp(cc) => {
                a.compare(width(from), x, y);
                a.cset(d, cond(cc));
            }
            Select => {
                a.compare(width(from), x, 31);
                a.select(w, d, y, z, 1);
            }
            Ireduce | Sextend | Uextend => {
                let bits = from.bits().min(to.bits());
                let base = if node.op == Sextend {
                    0x13000000
                } else {
                    0x53000000
                };
                a.rr(w | (w >> 9) | base | ((bits - 1) << 10), d, x); // sbfm / ubfm
            }
            LoadIndexed => {
                // ldr wd, [xn, wm, uxtw #2] 或 ldr wd, [xn, xm, lsl #2]
                let op = if f.value_type(node.args[1]) == I32 {
                    0xb8605800
                } else {
                    0xb8607800
                };
                a.rrr(op, d, x, y);
            }
            Load(offset, _) => a.memory(true, to, d, x, offset),
            Store(offset) => a.memory(false, from, x, y, offset),
            Load16(offset) => a.memory(true, I16, d, x, offset),
            Store16(offset) => a.memory(false, I16, x, y, offset),
            AtomicLoad | GcFlag => a.rr(0x88dffc00 | (w >> 1), d, x), // ldar
            StartBit => {
                a.rr(0xc8dffc00, 16, x); // ldar x16, [ptr]
                a.rrr(0x9ac02400, d, 16, y); // lsrv xd, x16, id，取低 6 位作为移位量
                a.rr(0x92400000, d, d); // and xd, xd, #1
            }
            AtomicStore => a.rr(0x889ffc00 | (w >> 1), x, y), // stlr
            AtomicCas => {
                a.cas(w, x, y, z);
                a.mov(d, 16)
            }
            AtomicMaskedStore => a.masked_store(x, y, z),
            AtomicOr => a.atomic_or(x, y),
            Fence => a.emit(0xd5033bbf), // dmb ish
            Read(slot) => a.stack(true, d, alloc.locals + slot),
            Write(slot) => a.stack(false, x, alloc.locals + slot),
            _ => unreachable!(),
        }
        a.write(out, d);
    }
}

#[cfg(test)]
mod tests;
