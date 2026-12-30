//! Java 内部调用固定使用 4 个参数寄存器，返回 rax 和 rdx。
//! Rust 边界使用宿主 ABI。栈上传入的第一个槽前还有返回地址。
use super::*;
pub const JAVA: &[u32] = &[CX, DX, 8, 9];
#[cfg(windows)]
const HOST: &[u32] = JAVA;
#[cfg(not(windows))]
const HOST: &[u32] = &[7, 6, DX, CX, 8, 9];
fn home(host: bool) -> usize {
    if cfg!(windows) && host {
        4
    } else {
        0
    }
}
pub fn slots(host: bool, n: usize) -> usize {
    home(host) + n.saturating_sub(if host { HOST } else { JAVA }.len())
}
pub fn arg(host: bool, i: usize, base: usize) -> Place {
    let regs = if host { HOST } else { JAVA };
    if i < regs.len() {
        Place::Reg(regs[i])
    } else {
        Place::Stack(base + home(host) + i - regs.len())
    }
}
pub fn result(i: usize) -> Place {
    Place::Reg([AX, DX][i])
}
