use super::*;
// 每组 16 字节。主循环一次搬 4 组，最后处理不足 4 组的部分。
#[cfg(all(target_arch = "aarch64", target_feature = "neon", not(miri)))]
#[inline]
pub(super) fn copy_neon(src: &[[AtomicU32; 4]], dst: &[[AtomicU32; 4]]) {
    let groups = src.len().min(dst.len());
    if groups == 0 {
        return;
    }
    // 将复制前的访问排在目标写入之前，将源读取排在复制后的访问之前。
    std::sync::atomic::fence(Release);
    // SAFETY: 两端是不同数组内对齐的 32 位单元，期间没有安全点。
    // LD1/ST1 的 .4s 按每个 32 位元素访存，不能换成整宽的 LDR/STR Q。
    unsafe {
        std::arch::asm!(
            "cbz {blocks}, 3f",
            "2:",
            "ld1 {{v0.4s, v1.4s, v2.4s, v3.4s}}, [{src}], #64",
            "st1 {{v0.4s, v1.4s, v2.4s, v3.4s}}, [{dst}], #64",
            "subs {blocks}, {blocks}, #1",
            "b.ne 2b",
            "3:",
            "cbz {tail}, 5f",
            "4:",
            "ld1 {{v0.4s}}, [{src}], #16",
            "st1 {{v0.4s}}, [{dst}], #16",
            "subs {tail}, {tail}, #1",
            "b.ne 4b",
            "5:",
            src = inout(reg) src.as_ptr() => _,
            dst = inout(reg) dst.as_ptr() => _,
            blocks = inout(reg) groups / 4 => _,
            tail = inout(reg) groups % 4 => _,
            out("v0") _, out("v1") _, out("v2") _, out("v3") _,
            options(nostack),
        );
    }
    std::sync::atomic::fence(Acquire);
}

#[cfg(all(target_feature = "neon", not(miri)))]
pub(super) fn hash(words: &[AtomicU32]) -> u32 {
    use std::arch::aarch64::*;
    let (blocks, tail) = words.as_chunks::<4>();
    let mut lanes = [0u32; 4];
    // SAFETY: 仅在 NEON 目标编译，两个本地数组都恰好容纳一个 128 位向量。
    unsafe {
        let mut sums = vdupq_n_u32(0);
        let step = vdupq_n_u32(961u32.wrapping_pow(4));
        for block in blocks {
            let parts = block.each_ref().map(|w| w.load(Acquire));
            let bits = vld1q_u32(parts.as_ptr());
            let lo = vandq_u32(bits, vdupq_n_u32(65535));
            let hi = vshrq_n_u32::<16>(bits);
            let add = vmlaq_n_u32(hi, lo, 31);
            sums = vmlaq_u32(add, sums, step);
        }
        vst1q_u32(lanes.as_mut_ptr(), sums);
    }
    let seed = lanes
        .into_iter()
        .fold(0u32, |h, v| h.wrapping_mul(961).wrapping_add(v));
    scalar_hash(tail, seed)
}
