//! 可执行页只在发布前可写。JIT 后端不直接调用系统 API。
#[cfg(unix)]
#[path = "unix/code_memory.rs"]
mod code_memory;
#[cfg(windows)]
#[path = "windows/code_memory.rs"]
mod code_memory;
pub(crate) use code_memory::CodeMemory;
#[cfg(windows)]
#[path = "windows/poll.rs"]
pub(crate) mod poll;
#[cfg(unix)]
#[path = "unix/poll.rs"]
pub(crate) mod poll;

// Unix 直接在 mkdir 时应用权限。Windows 继承父目录的 ACL。
pub(crate) fn create_dir(path: impl AsRef<std::path::Path>, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(mode).create(path)
    }
    #[cfg(windows)]
    {
        let _ = mode;
        std::fs::create_dir(path)
    }
}
