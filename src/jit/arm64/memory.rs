//! 先写后执行。发布前收回写权限，最后一个 Compiled 被释放时回收整个映射。
pub struct CodeMemory {
    pub base: usize,
    #[cfg(unix)]
    len: usize,
}

impl CodeMemory {
    #[cfg(unix)]
    pub fn publish(words: &[u32]) -> Result<Self, &'static str> {
        let len = std::mem::size_of_val(words);
        if !super::SUPPORTED || len == 0 {
            return Err("unsupported-jit-target");
        }
        // SAFETY: 匿名私有映射。仅在本函数内写入，复制的字节数与映射长度一致。
        unsafe {
            let ptr = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            );
            if ptr == libc::MAP_FAILED {
                return Err("jit-mmap");
            }
            let memory = Self {
                base: ptr as usize,
                len,
            };
            std::ptr::copy_nonoverlapping(words.as_ptr(), ptr.cast(), words.len());
            if libc::mprotect(ptr, len, libc::PROT_READ | libc::PROT_EXEC) != 0 {
                return Err("jit-protect");
            }
            #[cfg(target_os = "macos")]
            {
                unsafe extern "C" {
                    fn sys_icache_invalidate(addr: *mut libc::c_void, len: usize);
                }
                sys_icache_invalidate(ptr, len);
            }
            #[cfg(all(target_arch = "aarch64", target_os = "linux"))]
            {
                unsafe extern "C" {
                    fn __clear_cache(begin: *mut libc::c_void, end: *mut libc::c_void);
                }
                __clear_cache(ptr, ptr.byte_add(len));
            }
            Ok(memory)
        }
    }
    #[cfg(not(unix))]
    pub fn publish(_: &[u32]) -> Result<Self, &'static str> {
        Err("unsupported-jit-target")
    }
}
#[cfg(unix)]
impl Drop for CodeMemory {
    fn drop(&mut self) {
        // SAFETY: 映射由本对象独占，调用方持有 Compiled 直到机器码返回。
        unsafe {
            libc::munmap(self.base as *mut _, self.len);
        }
    }
}
