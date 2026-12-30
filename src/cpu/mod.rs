//! 只根据宿主实际支持的指令集选路径。同一份二进制可在不同 CPU 上运行。
use std::sync::atomic::{
    AtomicU32,
    Ordering::{Acquire, Release},
};

#[cfg(target_arch = "aarch64")]
mod arm64;
#[cfg(target_arch = "x86_64")]
mod x86_64;
#[cfg(target_arch = "x86_64")]
pub(crate) use x86_64::features;

#[cfg(not(target_arch = "x86_64"))]
pub(crate) fn lse() -> bool {
    #[cfg(target_arch = "aarch64")]
    return std::arch::is_aarch64_feature_detected!("lse");
    #[cfg(not(target_arch = "aarch64"))]
    false
}

// 数组已校验为不重叠的 32 位原子单元，不能用普通的宽存储覆盖共享数据。
#[inline]
pub(crate) fn copy_words(src: &[AtomicU32], dst: &[AtomicU32]) {
    debug_assert_eq!(src.len(), dst.len());
    #[cfg(all(target_arch = "aarch64", target_feature = "neon", not(miri)))]
    let (src, dst) = {
        let (reads, tail) = src.as_chunks::<4>();
        let (writes, rest) = dst.as_chunks::<4>();
        arm64::copy_neon(reads, writes);
        (tail, rest)
    };
    for (x, y) in src.iter().zip(dst) {
        y.store(x.load(Acquire), Release);
    }
}

#[inline]
fn scalar_hash(words: &[AtomicU32], mut hash: u32) -> u32 {
    for pair in words {
        let bits = pair.load(Acquire);
        let add = (bits & 65535) * 31 + (bits >> 16);
        hash = hash.wrapping_mul(961).wrapping_add(add);
    }
    hash
}

// 每个字是两个 UTF-16 码元。h = h * 31² + lo * 31 + hi。
// 长字符串分成 N 列并行计算，列间距为 961^N，最后按原顺序合并。
#[inline]
pub(crate) fn hash_pairs(words: &[AtomicU32]) -> i32 {
    if words.len() >= 32 {
        #[cfg(all(target_arch = "aarch64", target_feature = "neon", not(miri)))]
        return arm64::hash(words) as i32;
        #[cfg(all(target_arch = "x86_64", not(miri)))]
        if features().avx2 {
            // SAFETY: 已检查处理器和 OS 对 AVX2 的支持。
            return unsafe { x86_64::hash_avx2(words) } as i32;
        } else if features().sse41 {
            // SAFETY: 已检查 SSE4.1。
            return unsafe { x86_64::hash_sse41(words) } as i32;
        }
    }
    scalar_hash(words, 0) as i32
}

pub(crate) fn report() {
    let arch = std::env::consts::ARCH;
    let os = std::env::consts::OS;
    #[cfg(target_arch = "aarch64")]
    eprintln!(
        "[jit-stats] cpu={arch} os={os} neon={} lse={}",
        cfg!(target_feature = "neon"),
        lse()
    );
    #[cfg(target_arch = "x86_64")]
    {
        let cpu = features();
        eprintln!(
            "[jit-stats] cpu={arch} os={os} sse4.1={} popcnt={} lzcnt={} avx2={}",
            cpu.sse41, cpu.popcnt, cpu.lzcnt, cpu.avx2
        );
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    eprintln!("[jit-stats] cpu={arch} os={os}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_java_with_all_lane_tails() {
        let words: Vec<_> = (0u32..513)
            .map(|i| AtomicU32::new(i.wrapping_mul(0x9e3779b9) ^ u32::MAX))
            .collect();
        for n in 0..=words.len() {
            let mut expected = 0i32;
            for w in &words[..n] {
                let v = w.load(Acquire);
                for c in [v & 0xffff, v >> 16] {
                    expected = expected.wrapping_mul(31).wrapping_add(c as i32);
                }
            }
            assert_eq!(hash_pairs(&words[..n]), expected, "words={n}");
            assert_eq!(scalar_hash(&words[..n], 0), expected as u32);
        }
    }
}
