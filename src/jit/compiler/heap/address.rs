use super::*;
impl Output<'_> {
    pub(in crate::jit::compiler) fn pointer(
        &self,
        f: &mut Function,
        id: Value,
        fail: Block,
    ) -> Value {
        let offset = self.offset(f, id, fail);
        self.address(f, offset)
    }

    pub(in crate::jit::compiler) fn offset(
        &self,
        f: &mut Function,
        id: Value,
        fail: Block,
    ) -> Value {
        if let Some(obj) = self.fresh.get(&id) {
            return obj.receiver.offset;
        }
        if self.fresh_arrays.contains_key(&id) {
            return tlab::decode(f, id);
        }
        // 仅分配成功的 SSA 值已证明是对象起点。参数、堆读取和 GC 后重入仍校验。
        let max = f.load(
            I32,
            Memory::ReadOnly,
            self.table,
            offset_of!(Runtime, max_id) as i32,
        );
        let valid = f.icmp(IntCC::UnsignedLessThanOrEqual, id, max);
        if self.optimize_loop {
            f.reference_bounds.insert(valid);
        }
        check(f, valid, fail);
        // 起始位同时检查 null、未分配空间和指向对象内部的伪引用。
        let ptr = tlab::start_word(f, self, id);
        let live = f.start_bit(ptr, id);
        check(f, live, fail);
        self.check_contiguous(f, id, fail);
        if self.optimized {
            f.record_reference_check(id, max);
        }
        tlab::decode(f, id)
    }

    pub(in crate::jit::compiler) fn check_contiguous(
        &self,
        f: &mut Function,
        id: Value,
        fail: Block,
    ) {
        if self.concurrent_gc {
            let splits = self.gc_flag(f, offset_of!(Runtime, split_count));
            let lookup = f.create_block();
            let done = f.create_block();
            f.brif(splits, lookup, &[], done, &[]);
            f.switch_to_block(lookup);
            let ok = abi::helper(
                f,
                crate::jit::runtime::contiguous as *const () as usize,
                &[(I64, self.heap), (I32, id)],
                I32,
            );
            f.brif(ok, done, &[], fail, &[]);
            f.switch_to_block(done);
        }
    }

    // TLAB 游标从 0 开始，压缩引用从 1 开始。
    pub(in crate::jit::compiler) fn tlab_address(&self, f: &mut Function, cursor: Value) -> Value {
        let offset = f.iadd_imm(cursor, 8);
        self.address(f, offset)
    }

    pub(in crate::jit::compiler) fn address(&self, f: &mut Function, offset: Value) -> Value {
        let base = f.load(
            I64,
            Memory::ReadOnly,
            self.table,
            offset_of!(Runtime, reference_base) as i32,
        );
        f.iadd(base, offset)
    }
}
