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
        let entry = f.create_block();
        let join = f.create_block();
        self.returns.points.push(Point {
            pc: ins.pc,
            next: ins.pc
                + match ins.op {
                    0xb9 | 0xba => 5,
                    0xc2 | 0xc3 => 1,
                    _ => 3,
                },
            kinds: kinds.clone().into_boxed_slice(),
        });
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
        r.stack = regs.split_off(before.locals.len());
        r.locals = regs;
        r.fuel = fuel;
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
