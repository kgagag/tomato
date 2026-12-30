use super::*;
impl Output<'_> {
    pub(super) fn gc_flag(&self, f: &mut Function, offset: usize) -> Value {
        let flag = f.load(I64, Memory::ReadOnly, self.table, offset as i32);
        f.result(Op::GcFlag, &[flag], I32)
    }

    // 启用屏障后，收集器先握手再采样根。检查与提交之间不能有安全点。
    pub(in crate::jit::compiler) fn require_no_marking(&self, f: &mut Function, slow: Block) {
        if self.concurrent_gc {
            let active = self.gc_flag(f, offset_of!(Runtime, marking));
            let idle = f.icmp_imm(IntCC::Equal, active, 0);
            check(f, idle, slow);
        }
    }

    // 调用方先生成普通路径，再补上标记期间需要的屏障。
    pub(in crate::jit::compiler) fn marking_branch(&self, f: &mut Function) -> Option<Block> {
        self.concurrent_gc.then(|| {
            let barrier = f.create_block();
            self.require_no_marking(f, barrier);
            barrier
        })
    }
}
