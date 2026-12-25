//! 只在 Rust 测试中编译。A 走实际的 int 访问，B 在独立的 long[] 中模拟每字两个 int。
use super::*;
use std::sync::Barrier;
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
enum Layout {
    A,
    B,
}

// B 只用 64 位原子操作。邻居更新时沿用最新的另一半，不能误报目标 CAS 失败。
fn packed_write(
    word: &AtomicU64,
    mut old: u64,
    shift: u32,
    expected: Option<u32>,
    value: u32,
) -> (bool, u64) {
    let mask = (u32::MAX as u64) << shift;
    let mut retries = 0;
    loop {
        if expected.is_some_and(|v| (old >> shift) as u32 != v) {
            return (false, retries);
        }
        let new = (old & !mask) | ((value as u64) << shift);
        match word.compare_exchange(old, new, SeqCst, SeqCst) {
            Ok(_) => return (true, retries),
            Err(seen) => {
                old = seen;
                retries += 1;
            }
        }
    }
}

#[test]
fn packed_cas_retries_only_for_a_changed_neighbor() {
    for shift in [0, 32] {
        let neighbor = 123u64 << (32 - shift);
        let word = AtomicU64::new(neighbor);
        // 首次尝试用旧快照 0，模拟刚好有另一个线程写入了邻居。
        assert_eq!(packed_write(&word, 0, shift, Some(0), u32::MAX), (true, 1));
        assert_eq!(packed_write(&word, 0, shift, Some(0), 9), (false, 1));
        assert_eq!(word.load(SeqCst), neighbor | ((u32::MAX as u64) << shift));
    }
}

impl Layout {
    // 两边分配相同的字节数。按实际数组类型设置宽度，计时区不读取数组类型。
    fn allocate(self, heap: &mut Heap) -> u32 {
        let (kind, len) = match self {
            Self::A => (10, 66),
            Self::B => (11, 33),
        };
        heap.create_basic_array(kind, len, 1).unwrap() as u32
    }

    fn write(
        self,
        heap: &Heap,
        id: u32,
        offset: usize,
        expected: Option<u32>,
        value: u32,
    ) -> (bool, u64) {
        match self {
            Self::A => {
                if let Some(old) = expected {
                    (
                        heap.compare_exchange(id, offset, 4, old.into(), value.into()),
                        0,
                    )
                } else {
                    heap.write(heap.at(id, offset), 4, value.into());
                    (true, 0)
                }
            }
            Self::B => {
                let pos = heap.at(id, offset);
                let word = heap.word64(pos & !7);
                let shift = ((pos & 4) * 8) as u32;
                packed_write(word, word.load(SeqCst), shift, expected, value)
            }
        }
    }

    fn read(self, heap: &Heap, id: u32, offset: usize) -> u32 {
        let pos = heap.at(id, offset);
        match self {
            Self::A => heap.read(pos, 4) as u32,
            Self::B => (heap.read(pos & !7, 8) >> ((pos & 4) * 8)) as u32,
        }
    }
}

const BATCH: u32 = 256;

struct Sample {
    rate: f64,
    p99: f64,
    retries: f64,
}

fn measure(layout: Layout, offsets: &[usize], cas: bool, batches: u32) -> Sample {
    let mut heap = Heap::with_limit(4096);
    let id = layout.allocate(&mut heap);
    let ready = Barrier::new(offsets.len());
    // 两个线程分别递增和递减，避免错误地同时覆盖两半时，最终值碰巧相同。
    let step = |offset| if offset == 8 { 1u32 } else { u32::MAX };
    let workers = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for &offset in offsets {
            let local = heap.fork();
            let ready = &ready;
            handles.push(scope.spawn(move || {
                let mut samples = Vec::with_capacity(batches as usize);
                let mut retries = 0;
                let delta = step(offset);
                let mut old = 0u32;
                ready.wait();
                let start = Instant::now();
                for _ in 0..batches {
                    let begin = Instant::now();
                    for _ in 0..BATCH {
                        let next = old.wrapping_add(delta);
                        let (ok, failed) =
                            layout.write(&local, id, offset, cas.then_some(old), next);
                        assert!(ok, "each thread owns its target");
                        retries += failed;
                        old = next;
                    }
                    samples.push(begin.elapsed().as_nanos() as u64);
                }
                (start, Instant::now(), retries, samples)
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    for &offset in offsets {
        let expected = (batches * BATCH).wrapping_mul(step(offset));
        assert_eq!(layout.read(&heap, id, offset), expected);
    }
    // 只计第一个线程开始到最后一个线程结束的时间，不含创建线程、排序和校验。
    let start = workers.iter().map(|w| w.0).min().unwrap();
    let end = workers.iter().map(|w| w.1).max().unwrap();
    let retries: u64 = workers.iter().map(|w| w.2).sum();
    let mut times: Vec<_> = workers.into_iter().flat_map(|w| w.3).collect();
    times.sort_unstable();
    let writes = times.len() as f64 * BATCH as f64;
    Sample {
        rate: writes / (end - start).as_secs_f64() / 1e6,
        p99: times[(times.len() * 99).div_ceil(100) - 1] as f64 / 1000.0,
        retries: retries as f64 * 1000.0 / writes,
    }
}

#[test]
fn adjacent_writers_preserve_both_halves() {
    for layout in [Layout::A, Layout::B] {
        for cas in [false, true] {
            measure(layout, &[8, 12], cas, 32);
        }
    }
}

#[test]
#[ignore = "release-only heap access experiment"]
fn compare_atomic_widths() {
    if cfg!(debug_assertions) {
        panic!("run with --release");
    }
    println!("operation,offsets,round,layout,Mwrites_per_s,p99_us_per_256,retries_per_1000");
    for cas in [false, true] {
        let op = if cas { "cas" } else { "store" };
        for (case, offsets) in [
            ("single", &[8][..]),
            ("adjacent", &[8, 12]),
            ("next_word", &[8, 16]),
            ("separate", &[8, 264]),
        ] {
            for round in 0..=10 {
                let mut order = [Layout::A, Layout::B];
                if round % 2 == 0 {
                    order.reverse();
                }
                for layout in order {
                    let result = measure(layout, offsets, cas, 2048);
                    if round != 0 {
                        println!(
                            "{op},{case},{round},{layout:?},{:.3},{:.3},{:.3}",
                            result.rate, result.p99, result.retries
                        );
                    }
                }
            }
        }
    }
}
