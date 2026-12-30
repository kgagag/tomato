//! x86-64 JIT。每个方法的循环、方法体与适配器使用同一份映射。
pub(super) mod abi;
mod arithmetic;
mod asm;
mod atomic;
mod float;
mod frame;
mod instruction;
use super::*;
use alloc::{Allocation, Place};
use asm::Asm;
use frame::Frames;
const AX: u32 = 0;
const CX: u32 = 1;
const DX: u32 = 2;
const SP: u32 = 4;
pub const SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "linux", windows));

#[derive(Default)]
struct Generator {
    host: abi::Abi,
    a: Asm,
    frames: Frames,
    kernels: Vec<usize>,
    body: usize,
}
pub fn compile(
    body: &Function,
    kernels: &[Function],
    adapter: Option<&Function>,
    recursive: bool,
) -> Result<(CodeMemory, Entry, Option<usize>, usize), &'static str> {
    let mut g = Generator::default();
    for k in kernels {
        let at = g.function(k, false)?;
        g.kernels.push(at);
    }
    // 直接 Java 调用的最后一个隐藏参数来自 runtime.links_left。
    let direct = g.a.pos();
    let can_link = !recursive || body.params.len() <= abi::JAVA.regs.len();
    if recursive && can_link {
        let depth = body.params.len().checked_sub(1).ok_or("depth-arg")?;
        g.a.load(
            I32,
            abi::JAVA.regs[depth],
            abi::JAVA.regs[2],
            std::mem::offset_of!(crate::jit::Runtime, links_left) as i32,
        );
    }
    g.body = g.a.pos();
    let body_start = g.function(body, adapter.is_none())?;
    let start = if let Some(f) = adapter {
        g.function(f, true)?
    } else {
        body_start
    };
    let size = g.a.pos();
    g.frames.append_info(&mut g.a);
    let memory = CodeMemory::publish(&g.a.0, g.frames.ranges)?;
    // SAFETY: 宿主入口按 C ABI 接收 slots/heap/runtime。Compiled 持有包含入口的映射。
    let entry = unsafe { std::mem::transmute::<usize, Entry>(memory.base + start) };
    let typed = adapter.filter(|_| can_link).map(|_| memory.base + direct);
    Ok((memory, entry, typed, size))
}
impl Generator {
    fn function(&mut self, f: &Function, host: bool) -> Result<usize, &'static str> {
        let alloc = Allocation::with_slots(f, |op, n| self.host.for_call(op).slots(n))?;
        let entry = if host { self.host } else { abi::JAVA };
        let loc = &alloc.places;
        let a = &mut self.a;
        let start = a.pos();
        let size = self.frames.enter(a, &alloc, self.host.windows());
        for (i, &v) in f.block_params(alloc.order[0]).iter().enumerate() {
            a.copy(loc[v], entry.arg(i, 1 + size / 8));
        }
        let mut labels = vec![0; f.blocks.len()];
        let mut jumps = vec![];
        for (index, &b) in alloc.order.iter().enumerate() {
            labels[b] = a.pos();
            let next = alloc.order.get(index + 1).copied();
            for i in f.block_insts(b) {
                let node = &f.insts[i];
                match node.op {
                    Op::JumpTable => {
                        a.read(loc[node.args[0]], AX);
                        for (i, edge) in node.edges.iter().enumerate() {
                            a.put(&[0x3d]);
                            a.put(&(i as u32).to_le_bytes());
                            let skip = a.jmp(&[0x0f, 0x85]);
                            a.edge(f, loc, edge);
                            jumps.push((a.jmp(&[0xe9]), edge.block));
                            a.here(skip);
                        }
                        // IR 生成方已检查范围。
                        a.put(&[0x0f, 0x0b]);
                    }
                    Op::Jump | Op::Brif => {
                        if let [yes, _] = node.edges.as_slice() {
                            let test = node.args[0];
                            let cc = match loc[test] {
                                Place::Flags(i) if matches!(f.insts[i].op, Op::Icmp(_)) => {
                                    let Op::Icmp(cc) = f.insts[i].op else {
                                        unreachable!()
                                    };
                                    arithmetic::condition(cc)
                                }
                                p => {
                                    if !matches!(p, Place::Flags(_)) {
                                        a.read(p, AX)
                                    }
                                    a.rr(&[0x85], f.value_type(test) == I64, AX, AX);
                                    5
                                }
                            };
                            let skip = a.jmp(&[0x0f, 0x80 + (cc ^ 1)]);
                            a.edge(f, loc, yes);
                            jumps.push((a.jmp(&[0xe9]), yes.block));
                            a.here(skip);
                        }
                        let edge = node.edges.last().ok_or("edge")?;
                        a.edge(f, loc, edge);
                        if next != Some(edge.block) {
                            jumps.push((a.jmp(&[0xe9]), edge.block))
                        }
                    }
                    Op::Return => {
                        for (n, &v) in node.args.iter().enumerate() {
                            a.copy(abi::result(n), loc[v])
                        }
                        Frames::leave(a, &alloc)
                    }
                    Op::Call(_) | Op::Indirect | Op::JavaCall => {
                        let call_abi = self.host.for_call(node.op);
                        let skip = usize::from(!matches!(node.op, Op::Call(_)));
                        for (n, &v) in node.args[skip..].iter().enumerate() {
                            a.copy(call_abi.arg(n, 0), loc[v])
                        }
                        if let Op::Call(target) = node.op {
                            let dst = match target {
                                Target::Kernel(k) => {
                                    *self.kernels.get(k).ok_or("unknown-kernel")?
                                }
                                Target::Body => self.body,
                            };
                            let call = a.jmp(&[0xe8]);
                            a.patch(call, dst);
                        } else {
                            a.read(loc[node.args[0]], AX);
                            a.put(&[0xff, 0xd0]);
                        }
                        for (n, &v) in node.results.iter().enumerate() {
                            a.copy(loc[v], abi::result(n))
                        }
                    }
                    Op::Iconst(_) => (),
                    _ => a.instruction(f, &alloc, node)?,
                }
            }
        }
        for (at, b) in jumps {
            a.patch(at, labels[b])
        }
        self.frames.finish(a);
        Ok(start)
    }
}
