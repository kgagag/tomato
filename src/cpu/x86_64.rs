use super::*;
use std::arch::x86_64::*;
use std::sync::OnceLock;

pub(crate) struct Features {
    pub popcnt: bool,
    pub lzcnt: bool,
    pub sse41: bool,
    pub avx2: bool,
}

pub(crate) fn features() -> &'static Features {
    static CPU: OnceLock<Features> = OnceLock::new();
    CPU.get_or_init(|| Features {
        popcnt: is_x86_feature_detected!("popcnt"),
        lzcnt: is_x86_feature_detected!("lzcnt"),
        sse41: is_x86_feature_detected!("sse4.1"),
        avx2: is_x86_feature_detected!("avx2"),
    })
}

#[target_feature(enable = "avx2")]
pub(super) unsafe fn hash_avx2(words: &[AtomicU32]) -> u32 {
    let (blocks, tail) = words.as_chunks::<8>();
    let mut sums = _mm256_setzero_si256();
    let step = _mm256_set1_epi32(961u32.wrapping_pow(8) as i32);
    for block in blocks {
        // 堆只按原子字读，向量加载的来源是线程私有的临时数组。
        let lanes = block.each_ref().map(|w| w.load(Acquire));
        let bits = unsafe { _mm256_loadu_si256(lanes.as_ptr().cast()) };
        let lo = _mm256_and_si256(bits, _mm256_set1_epi32(65535));
        let hi = _mm256_srli_epi32::<16>(bits);
        let add = _mm256_add_epi32(_mm256_mullo_epi32(lo, _mm256_set1_epi32(31)), hi);
        sums = _mm256_add_epi32(_mm256_mullo_epi32(sums, step), add);
    }
    let mut lanes = [0u32; 8];
    // SAFETY: 输出数组恰好容纳八个 u32。
    unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast(), sums) };
    let seed = lanes
        .into_iter()
        .fold(0u32, |h, v| h.wrapping_mul(961).wrapping_add(v));
    scalar_hash(tail, seed)
}

#[target_feature(enable = "sse4.1")]
pub(super) unsafe fn hash_sse41(words: &[AtomicU32]) -> u32 {
    let (blocks, tail) = words.as_chunks::<4>();
    let mut sums = _mm_setzero_si128();
    let step = _mm_set1_epi32(961u32.wrapping_pow(4) as i32);
    for block in blocks {
        let lanes = block.each_ref().map(|w| w.load(Acquire));
        // SAFETY: lanes 是 16 字节的局部数组，loadu 不要求 16 字节对齐。
        let bits = unsafe { _mm_loadu_si128(lanes.as_ptr().cast()) };
        let lo = _mm_and_si128(bits, _mm_set1_epi32(65535));
        let hi = _mm_srli_epi32::<16>(bits);
        let add = _mm_add_epi32(_mm_mullo_epi32(lo, _mm_set1_epi32(31)), hi);
        sums = _mm_add_epi32(_mm_mullo_epi32(sums, step), add);
    }
    let mut lanes = [0u32; 4];
    // SAFETY: 输出数组恰好容纳四个 u32。
    unsafe { _mm_storeu_si128(lanes.as_mut_ptr().cast(), sums) };
    let seed = lanes
        .into_iter()
        .fold(0u32, |h, v| h.wrapping_mul(961).wrapping_add(v));
    scalar_hash(tail, seed)
}
