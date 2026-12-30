use super::*;
impl Asm {
    // 输入 rax=地址、rcx=预期值、rdx=新值。cmpxchg 在两条路径上都返回原值。
    pub fn cas(&mut self, wide: bool) {
        self.mov(8, AX);
        self.mov(AX, CX);
        self.put(&[0xf0]);
        self.mem(&[0x0f, 0xb1], wide, DX, 8, 0);
    }
    // 共享 32 位单元的窄字段，CAS 失败时以新读出的邻居值重试。
    pub fn masked(&mut self) {
        self.mov(8, AX);
        self.load(I32, AX, 8, 0);
        self.put(&[0xf7, 0xd1]);
        let retry = self.pos();
        self.mov(9, AX);
        self.rr(&[0x23], false, 9, CX);
        self.rr(&[0x0b], false, 9, DX);
        self.put(&[0xf0]);
        self.mem(&[0x0f, 0xb1], false, 9, 8, 0);
        let branch = self.jmp(&[0x0f, 0x85]);
        self.patch(branch, retry);
    }
}
