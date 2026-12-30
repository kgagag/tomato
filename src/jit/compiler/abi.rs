//! Java 方法间按实际类型传参。普通解释器入口保留原签名，适配器只在边界搬运参数。
use super::*;
// 高位表示已通过 Java 返回值检查。解释器适配器仍只返回原退出编号。
pub(super) const RETURNED: u32 = 1 << 31;

pub(super) fn adapter(input: &[Kind], recursive: bool) -> Function {
    let mut f = Function::new();
    f.params.extend([I64; 3]);
    let block = f.create_block();
    f.append_block_params_for_function_params(block);
    f.switch_to_block(block);
    let mut args = f.block_params(block).to_vec();
    let slots = args[0];
    for (i, &kind) in input.iter().enumerate() {
        if !matches!(kind, Empty | Tail) {
            args.push(read(&mut f, slots, i, kind).1);
        }
    }
    if recursive {
        args.push(f.load(I32, Memory::Plain, args[2], recursion::DEPTH));
    }
    let call = f.call(Target::Body, &args, &[I32, I64]);
    let exit = f.inst_results(call)[0];
    let exit = f.band_imm(exit, i64::from(!RETURNED));
    let value = f.inst_results(call)[1];
    f.store(value, slots, 0);
    f.return_(&[exit]);
    f
}

pub(super) fn helper(
    f: &mut Function,
    addr: usize,
    params: &[(Type, Value)],
    output: Type,
) -> Value {
    debug_assert!(params.iter().all(|&(t, v)| f.value_type(v) == t));
    let callee = f.iconst(I64, addr as i64);
    let args: Vec<_> = params.iter().map(|(_, value)| *value).collect();
    let call = f.indirect(callee, &args, &[output]);
    f.inst_results(call)[0]
}

impl Output<'_> {
    // 返回慢路径的入口块。命中时直接跳到调用后的汇合块。
    pub(super) fn typed_call(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        child: &Registers,
        target: MethodIndex,
        join: Block,
    ) -> Option<()> {
        use crate::jit::{
            calls::{self, Direct},
            Runtime,
        };
        use std::mem::offset_of;
        let Some(shape) = Direct::shape(child.locals.iter().map(|r| r.0)) else {
            return Some(());
        };
        let table = f.load(
            I64,
            Memory::Plain,
            self.table,
            offset_of!(Runtime, direct) as i32,
        );
        let base = (Direct::index(target) * std::mem::size_of::<Direct>()) as i32;
        let key = f.load(
            I64,
            Memory::Plain,
            table,
            base + offset_of!(Direct, key) as i32,
        );
        let input = f.load(
            I64,
            Memory::Plain,
            table,
            base + offset_of!(Direct, shape) as i32,
        );
        let method = f.icmp_imm(IntCC::Equal, key, Direct::key(target) as i64);
        let params = f.icmp_imm(IntCC::Equal, input, shape as i64);
        let hit = f.band(method, params);
        let depth = offset_of!(Runtime, links_left) as i32;
        let budget = offset_of!(Runtime, calls_left) as i32;
        let count = offset_of!(Runtime, typed_calls) as i32;
        let links = f.load(I64, Memory::Plain, self.table, depth);
        let calls = f.load(I32, Memory::Plain, self.table, budget);
        let room = f.icmp_imm(IntCC::NotEqual, links, 0);
        let fuel = f.icmp_imm(IntCC::UnsignedGreaterThan, calls, 1);
        let room = f.band(room, fuel);
        let hit = f.band(hit, room);
        let direct = f.create_block();
        let slow = f.create_block();
        f.brif(hit, direct, &[], slow, &[]);
        f.switch_to_block(direct);
        let left = f.iadd_imm(links, -1);
        f.store(left, self.table, depth);
        let left = f.iadd_imm(calls, -1);
        f.store(left, self.table, budget);
        let n = f.load(I64, Memory::Plain, self.table, count);
        let n = f.iadd_imm(n, 1);
        f.store(n, self.table, count);
        let entry = f.load(
            I64,
            Memory::Plain,
            table,
            base + offset_of!(Direct, entry) as i32,
        );
        let mut args = vec![self.slots, self.heap, self.table];
        args.extend(
            child
                .locals
                .iter()
                .filter(|r| !matches!(r.0, Empty | Tail))
                .map(|r| r.1),
        );
        let call = f.indirect(entry, &args, &[I32, I64]);
        f.insts[call].op = Op::JavaCall;
        let exit = f.inst_results(call)[0];
        let bits = f.inst_results(call)[1];
        f.store(links, self.table, depth);
        let success = f.icmp_imm(IntCC::SignedLessThan, exit, 0);
        let done = f.create_block();
        let suspend = f.create_block();
        f.brif(success, done, &[], suspend, &[]);
        f.switch_to_block(suspend);
        f.set_cold_block(suspend);
        let slot = f.load(
            I64,
            Memory::Plain,
            table,
            base + offset_of!(Direct, slot) as i32,
        );
        helper(
            f,
            calls::suspend as *const () as usize,
            &[
                (I64, self.table),
                (I64, slot),
                (I64, self.slots),
                (I32, exit),
            ],
            I32,
        );
        self.spill(f, r, pc, ResumeKind::Guard);
        f.switch_to_block(done);
        let method = &self.classes[target.class_id as usize].method_info[target.method_id as usize];
        let ty = method.descriptor.rsplit_once(')')?.1;
        let mut args = vec![r.fuel];
        if ty != "V" {
            let value = from_bits(f, bits, Kind::descriptor(ty)?);
            args.push(narrow_return(f, value.1, ty.as_bytes()[0]));
        }
        f.jump(join, &args);
        f.switch_to_block(slow);
        Some(())
    }
}
