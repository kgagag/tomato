//! 只让无副作用的静态方法直接调用本模块内的自身入口。
//! 所有层共用参数槽，调用者的局部变量和操作数仍保存在 SSA 寄存器中。
use super::*;
use crate::jit::runtime::Runtime;
use cranelift_codegen::ir::FuncRef;
use std::mem::offset_of;

const DEPTH: i32 = offset_of!(Runtime, recursion_left) as i32;
const CALLS: i32 = offset_of!(Runtime, calls_left) as i32;

pub(super) struct DirectCall {
    entry: FuncRef,
    args: Vec<Kind>,
    result: Kind,
    return_type: u8,
}

impl DirectCall {
    pub fn detect(
        frame: &StackFrame,
        classes: &crate::runtime::classes::Classes,
        input: &[Kind],
        entry: impl FnOnce() -> FuncRef,
    ) -> Option<Self> {
        // 限制单层栈空间和工作量，不进入循环、对象操作、其他方法或异常处理器。
        if frame.code.len() > 256
            || input.len() + frame.max_stack as usize > 32
            || !frame.code.contains(&0xb8)
        {
            return None;
        }
        let class = classes.get(frame.class)?;
        let method = class.method_info.get(frame.method_id as usize)?;
        if !class.init.initialized()
            || !MethodAccessFlag::Static.is_set(method.access_flag)
            || method.method_name.starts_with('<')
        {
            return None;
        }
        let desc = &method.descriptor;
        let layout = crate::interpreter::instructions::opcode_invoke::parameter_layout(desc)?;
        let ret = desc.rsplit_once(')')?.1;
        let result = Kind::descriptor(ret)?;
        if result == Ref || input.get(layout.slots..)?.iter().any(|&k| k != Empty) {
            return None;
        }
        let mut args = Vec::new();
        let mut slot = 0;
        for range in layout.parameters {
            let kind = Kind::descriptor(&desc[range])?;
            if kind == Ref
                || input.get(slot) != Some(&kind)
                || kind.wide() && input.get(slot + 1) != Some(&Tail)
            {
                return None;
            }
            args.push(kind);
            slot += 1 + usize::from(kind.wide());
        }
        let mut found = false;
        for ins in decode(&frame.code, 0, frame.code.len())?.0 {
            if ins.dest.is_some_and(|pc| pc <= ins.pc)
                || ins.cases.iter().any(|&(_, pc)| pc <= ins.pc)
            {
                return None;
            }
            match ins.op {
                0xb8 => {
                    if local_method(class, ins.arg as usize)?.method_id != method.method_id {
                        return None;
                    }
                    found = true;
                }
                0xac..=0xaf if TYPES[(ins.op - 0xac) as usize] == result => {}
                0..=0x2d | 0x36..=0x4e | 0x57..=0xab | 0xc8 => {}
                _ => return None,
            }
        }
        found.then(|| Self {
            entry: entry(),
            args,
            result,
            return_type: ret.as_bytes()[0],
        })
    }
}

impl Output<'_> {
    // 子调用需要解释器时，逐层退回到最外层尚未完成的 invokestatic。
    // 只重试该次纯计算，调用前已经求出的其他操作数仍然有效。
    pub(super) fn stop_recursion(&self, f: &mut FunctionBuilder) {
        let zero = f.ins().iconst(I32, 0);
        f.ins().store(MemFlagsData::new(), zero, self.table, CALLS);
    }

    pub(super) fn call_self(
        &mut self,
        f: &mut FunctionBuilder,
        r: &mut Registers,
        pc: usize,
    ) -> Option<()> {
        let call = self.recursive.as_ref()?;
        let start = r.stack.len().checked_sub(call.args.len())?;
        let fail = f.create_block();
        let flags = MemFlagsData::new();
        let depth = f.ins().load(I32, flags, self.table, DEPTH);
        let calls = f.ins().load(I32, flags, self.table, CALLS);
        let next = f.ins().iadd_imm(calls, -1);
        let room = f.ins().icmp_imm(IntCC::NotEqual, depth, 0);
        let work = f.ins().icmp_imm(IntCC::SignedGreaterThan, next, 0);
        let ok = f.ins().band(room, work);
        let invoke = f.create_block();
        f.ins().brif(ok, invoke, &[], fail, &[]);
        f.switch_to_block(invoke);
        let child = f.ins().iadd_imm(depth, -1);
        f.ins().store(flags, child, self.table, DEPTH);
        f.ins().store(flags, next, self.table, CALLS);
        let mut slot = 0;
        for (&reg, &kind) in r.stack[start..].iter().zip(&call.args) {
            if reg.0 != kind {
                return None;
            }
            let value = bits(f, reg);
            f.ins().store(flags, value, self.slots, slot * 8);
            slot += 1 + i32::from(kind.wide());
        }
        let (result, return_type) = (call.result, call.return_type);
        f.ins()
            .call(call.entry, &[self.slots, self.heap, self.table]);
        f.ins().store(flags, depth, self.table, DEPTH);
        let left = f.ins().load(I32, flags, self.table, CALLS);
        let success = f.ins().icmp_imm(IntCC::NotEqual, left, 0);
        self.checked(f, success, fail, r, pc);
        r.stack.truncate(start);
        let value = read(f, self.slots, 0, result).1;
        r.stack
            .push(Reg(result, narrow_return(f, value, return_type)));
        Some(())
    }
}
