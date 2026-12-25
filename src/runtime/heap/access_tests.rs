use super::*;
use crate::common::value::StackFrameValue::{Int, Long};
use crate::native::native_unsafe::atomic_write;
use std::sync::Barrier;
use std::time::{Duration, Instant};

#[test]
fn publication_exposes_initialized_header_and_array_layout() {
    let mut writer = Heap::with_limit(512);
    let reader = writer.fork();
    let start = Barrier::new(2);
    // 读线程只通过地址表发现新对象，不能依赖发送 ID 的锁来同步初始化。
    std::thread::scope(|scope| {
        let ready = &start;
        scope.spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            ready.wait();
            loop {
                for (id, slot) in reader.address_map.iter().enumerate().skip(1) {
                    if slot.load(Acquire) == 0 {
                        continue;
                    }
                    let id = id as u32;
                    let pos = reader.address(id as usize);
                    assert_eq!(pos % 8, 0);
                    assert!(reader.wide[pos / 8].load(Relaxed));
                    assert!(!reader.wide[pos / 8 + 1].load(Relaxed));
                    assert_eq!(reader.get_array_info(id), (Some(123), 12, 1));
                    assert_eq!(reader.get_array_length(id), 1);
                    assert_eq!(reader.get_reference_array_element(id, 0), None);
                    return;
                }
                assert!(Instant::now() < deadline, "array was never published");
                std::thread::yield_now();
            }
        });
        start.wait();
        writer.create_reference_array(123, 1, 1, 12).unwrap();
    });
}

#[test]
fn reclaimed_word_can_change_width_in_both_collectors() {
    for concurrent in [false, true] {
        let mut heap = Heap::with_limit(512);
        if concurrent {
            heap.enable_concurrent_gc().unwrap();
        }
        // int[2]、long[1] 和 double[1] 占用相同的 16 字节，必须复用同一物理地址。
        for kind in [10, 11, 10, 7, 10] {
            let len = if kind == 10 { 2 } else { 1 };
            let id = heap.create_basic_array(kind, len, 1).unwrap();
            assert_eq!(heap.address(id), 0);
            assert!(heap.wide[0].load(Relaxed));
            assert_eq!(heap.wide[1].load(Relaxed), kind != 10);
            for i in 0..len as usize {
                assert_eq!(heap.get_basic_array_element(id as u32, i), (kind, Some(0)));
                heap.put_basic_array_element(id as u32, i, u64::MAX);
            }
            heap.standalone().collect().unwrap();
            assert_eq!(heap.address_map[id].load(Acquire), 0);
            assert!(!heap.wide[0].load(Relaxed) && !heap.wide[1].load(Relaxed));
        }
    }
}

#[test]
fn unsafe_cas_checks_width_alignment_and_neighbors() {
    let mut heap = Heap::with_limit(512);
    let space = Metaspace::create();
    let ints = heap.create_basic_array(10, 2, 1).unwrap() as u32;
    let longs = heap.create_basic_array(11, 1, 1).unwrap() as u32;
    heap.put_basic_array_element(ints, 1, 123);
    let mut cas =
        |id, offset, op, old, new| atomic_write(&mut heap, &space, id, offset, op, Some(old), new);
    assert_eq!(
        cas(ints, 8, "compareAndSwapInt", Int(0), Int(-1)).unwrap(),
        Some(true)
    );
    assert_eq!(
        cas(ints, 8, "compareAndSwapInt", Int(0), Int(7)).unwrap(),
        Some(false)
    );
    assert_eq!(
        cas(longs, 8, "compareAndSwapLong", Long(0), Long(-1)).unwrap(),
        Some(true)
    );
    for result in [
        cas(ints, 9, "compareAndSwapInt", Int(0), Int(1)),
        cas(ints, 8, "compareAndSwapLong", Long(0), Long(1)),
        cas(longs, 12, "compareAndSwapInt", Int(-1), Int(1)),
    ] {
        assert_eq!(result.unwrap_err().type_name(), "IllegalArgumentException");
    }
    assert_eq!(
        heap.get_basic_array_element(ints, 0).1,
        Some(u32::MAX as u64)
    );
    assert_eq!(heap.get_basic_array_element(ints, 1).1, Some(123));
    assert_eq!(heap.get_basic_array_element(longs, 0).1, Some(u64::MAX));
}
