//! 可执行页只在发布前可写。JIT 后端不直接调用系统 API。
#[cfg(unix)]
#[path = "unix/code_memory.rs"]
mod code_memory;
#[cfg(windows)]
#[path = "windows/code_memory.rs"]
mod code_memory;
pub(crate) use code_memory::CodeMemory;
