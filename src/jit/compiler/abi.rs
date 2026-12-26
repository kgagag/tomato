//! Java 方法间按实际类型传参。普通解释器入口保留原签名，适配器只在边界搬运参数。
use super::*;
use cranelift_codegen::ir::Signature;
use cranelift_module::FuncId;

// 高位表示已通过 Java 返回值检查。解释器适配器仍只返回原退出编号。
pub(super) const RETURNED: u32 = 1 << 31;

pub(super) fn signature(conv: CallConv, kinds: impl Iterator<Item = Kind>) -> Signature {
    let mut sig = Signature::new(conv);
    sig.params.extend([I64, I64, I64].map(AbiParam::new));
    for kind in kinds {
        if !matches!(kind, Empty | Tail) {
            sig.params.push(AbiParam::new(kind.ty()));
        }
    }
    // 退出编号和 Java 返回值的原始位。回退时第二个结果保留恢复区的第一个槽。
    sig.returns.extend([I32, I64].map(AbiParam::new));
    sig
}

pub(super) fn adapter(
    module: &mut JITModule,
    func: FuncId,
    entry: FuncId,
    input: &[Kind],
) -> Result<usize, &'static str> {
    let mut ctx = module.make_context();
    ctx.func
        .signature
        .params
        .extend([I64, I64, I64].map(AbiParam::new));
    ctx.func.signature.returns.push(AbiParam::new(I32));
    let callee = module.declare_func_in_func(func, &mut ctx.func);
    let mut builder = FunctionBuilderContext::new();
    let mut f = FunctionBuilder::new(&mut ctx.func, &mut builder);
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
    let call = f.ins().call(callee, &args);
    let exit = f.inst_results(call)[0];
    let exit = f.ins().band_imm(exit, i64::from(!RETURNED));
    let value = f.inst_results(call)[1];
    f.ins().store(MemFlagsData::new(), value, slots, 0);
    f.ins().return_(&[exit]);
    f.seal_all_blocks();
    f.finalize();
    module
        .define_function(entry, &mut ctx)
        .map_err(|_| "adapter")?;
    Ok(ctx.compiled_code().ok_or("adapter")?.code_buffer().len())
}

pub(super) fn helper(
    f: &mut FunctionBuilder,
    addr: usize,
    params: &[(cranelift_codegen::ir::Type, Value)],
    output: cranelift_codegen::ir::Type,
) -> Value {
    let mut sig = Signature::new(f.func.signature.call_conv);
    // Rust 辅助函数始终使用宿主的 C 调用约定。
    sig.params
        .extend(params.iter().map(|(ty, _)| AbiParam::new(*ty)));
    sig.returns.push(AbiParam::new(output));
    let sig = f.import_signature(sig);
    let callee = f.ins().iconst(I64, addr as i64);
    let args: Vec<_> = params.iter().map(|(_, value)| *value).collect();
    let call = f.ins().call_indirect(sig, callee, &args);
    f.inst_results(call)[0]
}

impl Output<'_> {
    // 返回慢路径的入口块。命中时直接跳到调用后的汇合块。
    pub(super) fn typed_call(
        &mut self,
        f: &mut FunctionBuilder,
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
        let flags = MemFlagsData::new();
        let table = f
            .ins()
            .load(I64, flags, self.table, offset_of!(Runtime, direct) as i32);
        let base = (Direct::index(target) * std::mem::size_of::<Direct>()) as i32;
        let key = f
            .ins()
            .load(I64, flags, table, base + offset_of!(Direct, key) as i32);
        let input = f
            .ins()
            .load(I64, flags, table, base + offset_of!(Direct, shape) as i32);
        let method = f
            .ins()
            .icmp_imm(IntCC::Equal, key, Direct::key(target) as i64);
        let params = f.ins().icmp_imm(IntCC::Equal, input, shape as i64);
        let hit = f.ins().band(method, params);
        let depth = offset_of!(Runtime, links_left) as i32;
        let budget = offset_of!(Runtime, calls_left) as i32;
        let count = offset_of!(Runtime, typed_calls) as i32;
        let links = f.ins().load(I64, flags, self.table, depth);
        let calls = f.ins().load(I32, flags, self.table, budget);
        let room = f.ins().icmp_imm(IntCC::NotEqual, links, 0);
        let fuel = f.ins().icmp_imm(IntCC::UnsignedGreaterThan, calls, 1);
        let room = f.ins().band(room, fuel);
        let hit = f.ins().band(hit, room);
        let direct = f.create_block();
        let slow = f.create_block();
        f.ins().brif(hit, direct, &[], slow, &[]);
        f.switch_to_block(direct);
        let left = f.ins().iadd_imm(links, -1);
        f.ins().store(flags, left, self.table, depth);
        let left = f.ins().iadd_imm(calls, -1);
        f.ins().store(flags, left, self.table, budget);
        let n = f.ins().load(I64, flags, self.table, count);
        let n = f.ins().iadd_imm(n, 1);
        f.ins().store(flags, n, self.table, count);
        let entry = f
            .ins()
            .load(I64, flags, table, base + offset_of!(Direct, entry) as i32);
        let sig = f.import_signature(signature(
            f.func.signature.call_conv,
            child.locals.iter().map(|r| r.0),
        ));
        let mut args = vec![self.slots, self.heap, self.table];
        args.extend(
            child
                .locals
                .iter()
                .filter(|r| !matches!(r.0, Empty | Tail))
                .map(|r| r.1),
        );
        let call = f.ins().call_indirect(sig, entry, &args);
        let exit = f.inst_results(call)[0];
        let bits = f.inst_results(call)[1];
        f.ins().store(flags, links, self.table, depth);
        let success = f.ins().icmp_imm(IntCC::SignedLessThan, exit, 0);
        let done = f.create_block();
        let suspend = f.create_block();
        f.ins().brif(success, done, &[], suspend, &[]);
        f.switch_to_block(suspend);
        f.set_cold_block(suspend);
        let slot = f
            .ins()
            .load(I64, flags, table, base + offset_of!(Direct, slot) as i32);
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
        let mut args = vec![BlockArg::Value(r.fuel)];
        if ty != "V" {
            let value = from_bits(f, bits, Kind::descriptor(ty)?);
            args.push(BlockArg::Value(narrow_return(f, value.1, ty.as_bytes()[0])));
        }
        f.ins().jump(join, &args);
        f.switch_to_block(slow);
        Some(())
    }
}
