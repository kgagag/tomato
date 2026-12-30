//! 只编译宿主后端，调用入口、分配算法和执行测试保持一致。
use super::{ir::*, Entry};
use crate::os::CodeMemory;
use Type::*;
mod alloc;
#[cfg(target_arch = "x86_64")]
mod x86_64;
#[cfg(target_arch = "x86_64")]
pub(super) use x86_64::{compile, SUPPORTED};
#[cfg(not(target_arch = "x86_64"))]
mod arm64;
#[cfg(not(target_arch = "x86_64"))]
pub(super) use arm64::{compile, SUPPORTED};
#[cfg(all(
    test,
    any(
        all(target_arch = "aarch64", any(target_os = "macos", target_os = "linux")),
        all(
            target_arch = "x86_64",
            any(target_os = "macos", target_os = "linux", windows)
        )
    )
))]
mod tests;
