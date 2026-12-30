//! 只编译宿主后端，调用入口、分配算法和执行测试保持一致。
use super::{ir::*, Entry};
use crate::os::CodeMemory;
use Type::*;
mod alloc;
mod arm64;
pub(super) use arm64::{compile, SUPPORTED};
#[cfg(all(
    test,
    target_arch = "aarch64",
    any(target_os = "macos", target_os = "linux")
))]
mod tests;
