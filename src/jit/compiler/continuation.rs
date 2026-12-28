//! 调用点有两条正常返回路径。直接调用沿用 SSA 值，解释执行后从 Java 帧重新载入。
use super::*;
use crate::jit::{continuation::Point, runtime::Runtime};
use cranelift_frontend::Switch;
use std::mem::offset_of;

#[derive(Default)]
pub(super) struct Returns {
    pub points: Vec<Point>,
    entries: Vec<Block>,
}

fn result_types(class: &Class, ins: &Instruction, before: &Registers) -> Option<Vec<Kind>> {
    if matches!(ins.op, 0xc2 | 0xc3) {
        // monitorenter 和 monitorexit 成功后，解释器只弹出锁对象。
        let mut kinds: Vec<_> = before.all().map(|r| r.0).collect();
        return (!before.stack.is_empty() && kinds.pop() == Some(Ref)).then_some(kinds);
    }
    let pool = &class.constant_pool;
    let sig = match pool.get(ins.arg as usize)? {
        Cp::Methodref(_, s) | Cp::InterfaceMethodref(_, s) if ins.op != 0xba => *s,
        Cp::InvokeDynamic(_, s) if ins.op == 0xba => *s,
        _ => return None,
    };
    let Cp::NameAndType(_, desc) = pool.get(sig as usize)? else {
        return None;
    };
    let Cp::Utf8(desc) = pool.get(*desc as usize)? else {
        return None;
    };
    let layout = crate::interpreter::instructions::opcode_invoke::parameter_layout(desc)?;
    let args = layout.parameters.len() + usize::from(!matches!(ins.op, 0xb8 | 0xba));
    let mut kinds: Vec<_> = before.all().map(|r| r.0).collect();
    kinds.truncate(before.locals.len() + before.stack.len().checked_sub(args)?);
    let ty = desc.rsplit_once(')')?.1;
    if ty != "V" {
        kinds.push(Kind::descriptor(ty)?)
    }
    (kinds.len() <= SLOTS).then_some(kinds)
}

impl Output<'_> {
    pub(super) fn after_instruction(
        &mut self,
        f: &mut FunctionBuilder,
        class: &Class,
        ins: &Instruction,
        r: &mut Registers,
        before: &Registers,
        direct: bool,
    ) -> Option<()> {
        let kinds = result_types(class, ins, before)?;
        let entry = self.reload(f, r, kinds.clone(), direct)?;
        self.returns.points.push(Point {
            entry,
            pc: ins.pc,
            next: ins.pc
                + match ins.op {
                    0xb9 | 0xba => 5,
                    0xc2 | 0xc3 => 1,
                    _ => 3,
                },
            kinds: kinds.into_boxed_slice(),
        });
        Some(())
    }

    // 正常进入和暂停恢复先汇合，再读取数组头。普通回跳跳过这里。
    pub(super) fn loop_entry(
        &mut self,
        f: &mut FunctionBuilder,
        r: &mut Registers,
        live: liveness::Live,
    ) -> Option<u32> {
        r.keep_live(live);
        let kinds = r.all().map(|v| v.0).collect();
        self.reload(f, r, kinds, true)
    }

    // 调用返回与 GC 恢复共用入口分派。入口只接收 Java 值，不携带回收前的堆地址。
    fn reload(
        &mut self,
        f: &mut FunctionBuilder,
        r: &mut Registers,
        kinds: Vec<Kind>,
        direct: bool,
    ) -> Option<u32> {
        let entry = f.create_block();
        let join = f.create_block();
        self.returns.entries.push(entry);
        if direct {
            if !r.all().map(|v| v.0).eq(kinds.iter().copied()) {
                return None;
            }
            let mut args = vec![BlockArg::Value(r.fuel)];
            args.extend(
                r.all()
                    .filter(|v| !matches!(v.0, Empty | Tail))
                    .map(|v| BlockArg::Value(v.1)),
            );
            f.ins().jump(join, &args);
        }

        f.switch_to_block(entry);
        f.set_cold_block(entry);
        let budget = f.ins().iconst(I32, super::super::LOOP_BUDGET);
        let mut args = vec![BlockArg::Value(budget)];
        let fuel = f.append_block_param(join, I32);
        let mut regs = Vec::with_capacity(kinds.len());
        for (i, k) in kinds.into_iter().enumerate() {
            if matches!(k, Empty | Tail) {
                regs.push(Reg(k, fuel));
            } else {
                args.push(BlockArg::Value(read(f, self.slots, i, k).1));
                regs.push(Reg(k, f.append_block_param(join, k.ty())));
            }
        }
        f.ins().jump(join, &args);
        f.switch_to_block(join);
        // 原局部变量和返回值的声明类型在解释器返回后仍成立，堆地址必须重新计算。
        if direct && self.optimized {
            for (old, new) in r.all().zip(&regs) {
                if old.0 == Ref {
                    if let Some(desc) = self.known_types.get(&old.1).cloned() {
                        self.known_types.insert(new.1, desc);
                    }
                }
            }
        }
        r.stack = regs.split_off(r.locals.len());
        r.locals = regs;
        r.fuel = fuel;
        Some(self.returns.entries.len() as u32)
    }

    // 热路径只递减计数。没有暂停或升级请求时在机器码中重置计数，不写回 Java 帧。
    pub(super) fn loop_poll(
        &mut self,
        f: &mut FunctionBuilder,
        r: &mut Registers,
        ins: &Instruction,
        loop_entry: Option<u32>,
        live: liveness::Live,
    ) -> Option<()> {
        let check = f.create_block();
        let spill = f.create_block();
        let pass = f.create_block();
        let header = if matches!(ins.op, 0xa7 | 0xc8) {
            self.labels.get(&ins.dest?).cloned()
        } else {
            None
        };
        let left = f.ins().iadd_imm(r.fuel, -1);
        let fast = f.ins().icmp_imm(IntCC::NotEqual, left, 0);
        let fuel = if header.is_some() {
            f.ins().brif(fast, pass, &[], check, &[]);
            left
        } else {
            let fuel = f.append_block_param(pass, I32);
            f.ins()
                .brif(fast, pass, &[BlockArg::Value(left)], check, &[]);
            fuel
        };
        f.switch_to_block(check);
        f.set_cold_block(check);
        // 直接调用的优化版不参与上层调用者的升级计数。
        let optimized = f.ins().iconst(I32, i64::from(self.optimized));
        let stop = abi::helper(
            f,
            crate::jit::runtime::poll as *const () as usize,
            &[(I64, self.heap), (I64, self.table), (I32, optimized)],
            I32,
        );
        // 单独标冷，避免后端把重置预算的跳转放进每一轮的正常路径。
        let again = f.create_block();
        f.ins().brif(stop, spill, &[], again, &[]);
        f.switch_to_block(again);
        f.set_cold_block(again);
        let budget = f.ins().iconst(I32, crate::jit::LOOP_BUDGET);
        // goto 的两条慢路径都直接回循环头，常规回跳不搬运任何额外的寄存器。
        if let Some((head, params)) = &header {
            let mut args = vec![BlockArg::Value(budget)];
            for (k, v) in params.all().zip(r.all()) {
                if !matches!(k.0, Empty | Tail) {
                    args.push(BlockArg::Value(v.1));
                }
            }
            f.ins().jump(*head, &args);
        } else {
            f.ins().jump(pass, &[BlockArg::Value(budget)]);
        }

        // OSR 和有准备块的循环已有恢复入口。内联帧仍由解释器逐层恢复。
        let reload = self.parents.is_empty() && loop_entry.is_none();
        let entry = if !self.parents.is_empty() {
            None
        } else {
            Some(loop_entry.unwrap_or(self.returns.entries.len() as u32 + 1))
        };
        f.switch_to_block(spill);
        f.set_cold_block(spill);
        r.fuel = left;
        r.keep_live(live);
        self.spill(f, r, ins.pc, ResumeKind::Poll(entry));
        if let (true, Some((head, params))) = (reload, &header) {
            let block = f.create_block();
            self.returns.entries.push(block);
            f.switch_to_block(block);
            f.set_cold_block(block);
            let mut args = vec![BlockArg::Value(
                f.ins().iconst(I32, crate::jit::LOOP_BUDGET),
            )];
            for (i, &Reg(k, _)) in params.all().enumerate() {
                if !matches!(k, Empty | Tail) {
                    args.push(BlockArg::Value(read(f, self.slots, i, k).1));
                }
            }
            f.ins().jump(*head, &args);
        }
        f.switch_to_block(pass);
        r.fuel = fuel;
        if reload && header.is_none() {
            let kinds = r.all().map(|v| v.0).collect();
            self.reload(f, r, kinds, true)?;
            self.last_array = None;
        }
        Some(())
    }
}
impl Returns {
    pub fn dispatch(&self, f: &mut FunctionBuilder, start: Block, table: Value) {
        if self.entries.is_empty() {
            f.ins().jump(start, &[]);
            return;
        }
        let offset = offset_of!(Runtime, resume) as i32;
        let key = f.ins().load(I32, MemFlagsData::new(), table, offset);
        // 子调用共用 Runtime。清零后其他方法总是从普通入口开始。
        let zero = f.ins().iconst(I32, 0);
        f.ins().store(MemFlagsData::new(), zero, table, offset);
        let mut switch = Switch::new();
        for (i, &block) in self.entries.iter().enumerate() {
            switch.set_entry(i as u128 + 1, block)
        }
        switch.emit(f, key, start);
    }
}
