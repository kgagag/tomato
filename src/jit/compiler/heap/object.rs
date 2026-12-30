use super::*;
impl Output<'_> {
    // new 的类号和偏移已经确定。重入时 SSA 值会重新定义，不传播 GC 前的偏移。
    pub(in crate::jit::compiler) fn new_instance(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        class: usize,
    ) -> Reg {
        let fast = tlab::instance(f, self, &self.classes[class]);
        let cid = f.iconst(I64, class as i64);
        let reference = abi::helper(
            f,
            crate::jit::runtime::allocate as *const () as usize,
            &[(I64, self.heap), (I64, self.table), (I64, cid)],
            I64,
        );
        let call = f.value_def(reference).inst().unwrap();
        let reference = if let Some((_, _, done)) = fast {
            f.jump(done, &[reference]);
            f.switch_to_block(done);
            f.block_params(done)[0]
        } else {
            reference
        };
        let id = f.ireduce(I32, reference);
        self.guard(f, id, r, pc);
        let offset = tlab::decode(f, reference);
        self.fresh.insert(
            id,
            objects::Allocation {
                receiver: Receiver {
                    id,
                    offset,
                    class: class as u32,
                    ptr: None,
                },
                call,
                fast: fast.map(|(enter, slow, _)| (enter, slow)),
                fields: vec![],
            },
        );
        if self.optimize_loop {
            self.scalars.start(f, &self.classes[class], id);
        }
        Reg(Ref, id)
    }

    // 最近访问的字段只用来猜测类型，分支汇合后仍须检查实际对象头。
}
