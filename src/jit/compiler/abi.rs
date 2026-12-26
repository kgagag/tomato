//! Java 方法间按实际类型传参。普通解释器入口保留原签名，适配器只在边界搬运参数。
use super::*;
use cranelift_codegen::ir::Signature;
use cranelift_module::FuncId;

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
        use crate::jit::calls;
        let index = f.ins().iconst(I32, self.operations.len() as i64);
        self.operations.push(Operation::Link(
            target,
            child.locals.iter().map(|v| v.0).collect(),
        ));
        let entry = helper(
            f,
            calls::begin as *const () as usize,
            &[(I64, self.table), (I32, index)],
            I64,
        );
        let hit = f.ins().icmp_imm(IntCC::NotEqual, entry, 0);
        let direct = f.create_block();
        let slow = f.create_block();
        f.ins().brif(hit, direct, &[], slow, &[]);
        f.switch_to_block(direct);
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
        let status = helper(
            f,
            calls::end as *const () as usize,
            &[
                (I64, self.table),
                (I64, self.heap),
                (I64, self.slots),
                (I32, exit),
                (I64, bits),
            ],
            I32,
        );
        self.guard(f, status, r, pc);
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
