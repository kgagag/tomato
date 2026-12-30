//! 一块内存包含方法、循环、入口和 Win64 展开信息。发布后无写权限。
use std::ffi::c_void;
type Ptr = *mut c_void;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(address: Ptr, size: usize, kind: u32, protection: u32) -> Ptr;
    fn VirtualFree(address: Ptr, size: usize, kind: u32) -> i32;
    fn VirtualProtect(address: Ptr, size: usize, protection: u32, old: *mut u32) -> i32;
    fn FlushInstructionCache(process: Ptr, address: Ptr, size: usize) -> i32;
    fn GetCurrentProcess() -> Ptr;
    fn RtlAddFunctionTable(table: *mut [u32; 3], count: u32, base: u64) -> u8;
    fn RtlDeleteFunctionTable(table: *mut [u32; 3]) -> u8;
}
pub struct CodeMemory {
    pub base: usize,
    functions: Box<[[u32; 3]]>,
}
impl CodeMemory {
    pub fn publish(bytes: &[u8], functions: Vec<[u32; 3]>) -> Result<Self, &'static str> {
        if bytes.is_empty() {
            return Err("empty-code");
        }
        // SAFETY: 本模块独占映射。失败路径由 Drop 回收，成功后展开表与代码同寿命。
        unsafe {
            let p = VirtualAlloc(std::ptr::null_mut(), bytes.len(), 0x3000, 4);
            if p.is_null() {
                return Err("jit-alloc");
            }
            let mut memory = Self {
                base: p as usize,
                functions: Box::default(),
            };
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast(), bytes.len());
            let mut old = 0;
            if VirtualProtect(p, bytes.len(), 0x20, &mut old) == 0
                || FlushInstructionCache(GetCurrentProcess(), p, bytes.len()) == 0
            {
                return Err("jit-protect");
            }
            let mut table = functions.into_boxed_slice();
            if !table.is_empty()
                && RtlAddFunctionTable(table.as_mut_ptr(), table.len() as u32, p as u64) == 0
            {
                return Err("jit-unwind");
            }
            memory.functions = table;
            Ok(memory)
        }
    }
}
impl Drop for CodeMemory {
    fn drop(&mut self) {
        // SAFETY: 最后一个代码引用已释放，先注销再释放映射。
        unsafe {
            if !self.functions.is_empty() {
                RtlDeleteFunctionTable(self.functions.as_mut_ptr());
            }
            VirtualFree(self.base as Ptr, 0, 0x8000);
        }
    }
}
