use super::*;

#[test]
fn array_copy_matches_copy_within_for_every_primitive_layout() {
    check_array_copies(&mut Heap::with_limit(4096));
}

#[test]
fn primitive_copies_preserve_both_edges() {
    const N: u32 = 140;
    let mut heap = Heap::with_limit(8192);
    for atype in [4, 5, 6, 8, 9, 10] {
        let src = heap.create_basic_array(atype, N, 1).unwrap() as u32;
        let dst = heap.create_basic_array(atype, N, 1).unwrap() as u32;
        let mask = if atype == 4 {
            1
        } else {
            (1u64 << (8 * primitive_width(atype))) - 1
        };
        let value = |i: u32| (u64::from(i + 1) * 0x8172_6355) & mask;
        for i in 0..N {
            heap.put_basic_array_element(src, i as usize, value(i));
        }
        for from in 0..4 {
            for to in 0..4 {
                for len in [
                    0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 23, 24, 25, 31, 32, 33, 47, 48, 49, 63,
                    64, 65, 95, 96, 97, 129, 137,
                ] {
                    for i in 0..N {
                        heap.put_basic_array_element(dst, i as usize, mask);
                    }
                    assert!(heap.try_copy_primitive(src, from, dst, to, len));
                    for i in 0..N {
                        let expected = if (to..to + len).contains(&i) {
                            value(i - to + from)
                        } else {
                            mask
                        };
                        assert_eq!(
                            heap.get_basic_array_element(dst, i as usize).1,
                            Some(expected),
                            "type={atype} from={from} to={to} len={len} index={i}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn rejected_primitive_copies_leave_the_destination_untouched() {
    let mut heap = Heap::with_limit(4096);
    let src = heap.create_basic_array(5, 66, 1).unwrap() as u32;
    let dst = heap.create_basic_array(5, 66, 1).unwrap() as u32;
    let shorts = heap.create_basic_array(9, 66, 1).unwrap() as u32;
    for i in 0..66 {
        heap.put_basic_array_element(dst, i, i as u64 + 1);
    }
    assert!(heap.try_copy_primitive(src, 66, dst, 66, 0));
    for (from, to, len) in [
        (0, 0, 67),
        (3, 0, 64),
        (0, 3, 64),
        (67, 0, 0),
        (0, 67, 0),
        (u32::MAX, 0, 2),
        (0, u32::MAX, 2),
    ] {
        assert!(!heap.try_copy_primitive(src, from, dst, to, len));
    }
    assert!(!heap.try_copy_primitive(dst, 0, dst, 1, 16));
    assert!(!heap.try_copy_primitive(shorts, 0, dst, 0, 16));
    for i in 0..66 {
        assert_eq!(heap.get_basic_array_element(dst, i).1, Some(i as u64 + 1));
    }
}

#[test]
fn aborted_resize_preserves_old_slots_and_clears_unpublished_space() {
    for concurrent in [false, true] {
        let space = Metaspace::create();
        let mut heap = Heap::with_limit(4096);
        if concurrent {
            heap.enable_concurrent_gc().unwrap();
        }
        let old = heap.create_reference_array(0, 16, 1, 12).unwrap() as u32;
        heap.put_reference_array_element(old, 0, old.into());
        let ids = heap.live_ids();
        let failed = heap.jit_grow_references(&space, old, 0, 16, |_, _, dst| {
            dst[17].store(old, Relaxed);
            false
        });
        assert!(failed.is_none());
        assert_eq!(heap.live_ids(), ids);
        assert_eq!(heap.get_reference_array_element(old, 0), Some(old.into()));
        let new = heap
            .jit_grow_references(&space, old, 0, 16, |_, _, dst| {
                assert!(dst.iter().all(|slot| slot.load(Relaxed) == 0));
                dst[1].store(old, Relaxed);
                true
            })
            .unwrap();
        assert_eq!(heap.get_reference_array_element(old, 0), None);
        assert_eq!(heap.get_reference_array_element(new, 1), Some(old.into()));
    }
}

#[test]
fn paired_reads_require_a_published_narrow_instance_of_the_exact_class() {
    let mut heap = Heap::with_limit(1024);
    let mut space = Metaspace::create();
    let mut plain = Class::new();
    plain.id = space.classes.len();
    let id = plain.id as u32;
    plain.instance_size = 16;
    let obj = heap.create_object(&plain).unwrap() as u32;
    heap.put_field_i32(obj, 0, 17);
    heap.put_field_i32(obj, 12, -1);
    space.classes.push(plain);
    let mut wide = Class::new();
    wide.id = space.classes.len();
    wide.instance_size = 16;
    wide.wide_offsets.push(4);
    let other = heap.create_object(&wide).unwrap() as u32;
    space.classes.push(wide);
    let fields = heap.jit_field_reader(&space, id, 0, 12).unwrap();
    assert_eq!(fields.read(obj), Some((17, u32::MAX)));
    assert_eq!(fields.read(0), None);
    assert_eq!(fields.read(obj + 1), None);
    assert_eq!(fields.read(other), None);
    assert!(heap.jit_field_reader(&space, id, 2, 12).is_none());
    assert!(heap.jit_field_reader(&space, id, 0, 16).is_none());
    assert!(heap.jit_field_reader(&space, id + 1, 0, 12).is_none());
}

#[test]
fn split_arrays_copy_in_both_directions_and_instances_keep_field_widths() {
    let mut heap = Heap::with_limit(1024);
    heap.enable_concurrent_gc().unwrap();
    for i in 0..128 {
        let id = heap.create_basic_array(8, 0, 1).unwrap();
        if i % 2 == 0 {
            heap.roots.temporary.push(id as u32);
        }
    }
    heap.standalone().collect().unwrap();
    // 剩下的空洞只有 8 字节。JIT 在分配前退出，解释器仍能使用分段空间。
    let free = heap.free_bytes();
    assert!(heap
        .jit_alloc(&Metaspace::create())
        .basic_array(10, 2, 1)
        .is_err());
    assert_eq!(heap.free_bytes(), free);
    assert_eq!(heap.split_count.load(Acquire), 0);
    check_array_copies(&mut heap);
    let mut class = Class::new();
    class.instance_size = 24;
    class.wide_offsets.push(12);
    let obj = heap.create_object(&class).unwrap() as u32;
    heap.put_field_i32(obj, 4, -13);
    heap.put_field_i64(obj, 12, i64::MIN);
    heap.put_field_i16(obj, 20, -200);
    let copy = heap.clone_instance(obj, &class).unwrap() as u32;
    assert_ne!(heap.location(copy) & SPLIT, 0);
    assert!(heap.split_count.load(Acquire) > 0);
    assert_eq!(heap.get_field_i32(copy, 4), -13);
    assert_eq!(heap.get_field_i64(copy, 12), i64::MIN);
    assert_eq!(heap.get_field_i16(copy, 20), -200);
    heap.roots.temporary.clear();
    heap.standalone().collect().unwrap();
    assert!(heap.segments.read().unwrap().is_empty());
    assert_eq!(heap.split_count.load(Acquire), 0);
    assert_eq!(heap.free_bytes(), 1024);
}

fn check_array_copies(heap: &mut Heap) {
    const N: usize = 9;
    for atype in 4..=11 {
        let id = heap.create_basic_array(atype, N as u32, 1).unwrap() as u32;
        let mask = u64::MAX >> (64 - primitive_width(atype) * 8);
        let values: [u64; N] = std::array::from_fn(|i| {
            let n = i as u64;
            if atype == 4 {
                n & 1
            } else {
                (n * 0x0102_0304_0506_0708) & mask
            }
        });
        for len in 0..=N {
            for src in 0..=N - len {
                for dst in 0..=N - len {
                    let mut expected = values;
                    expected.copy_within(src..src + len, dst);
                    for (i, value) in values.into_iter().enumerate() {
                        heap.put_basic_array_element(id, i, value);
                    }
                    heap.copy_array(id, src, id, dst, len);
                    let actual: [u64; N] =
                        std::array::from_fn(|i| heap.get_basic_array_element(id, i).1.unwrap());
                    assert_eq!(
                        expected, actual,
                        "type={atype} src={src} dst={dst} len={len}"
                    );
                }
            }
        }
    }
}

#[test]
fn only_the_published_class_mirror_has_a_cached_name() {
    let heap = Heap::with_limit(256);
    assert_eq!(heap.put_into_class_constant_pool("A".into(), 1), 1);
    assert_eq!(heap.put_into_class_constant_pool("A".into(), 2), 1);
    assert_eq!(heap.mirror_name(1).as_deref(), Some("A"));
    assert!(heap.mirror_name(2).is_none());
    assert_eq!(heap.get_constant_pool_class("A"), Some(1));
}

#[test]
fn string_view_only_accepts_one_dimensional_char_arrays() {
    let mut heap = Heap::with_limit(512);
    let id = heap.create_basic_array(5, 3, 1).unwrap() as u32;
    for (i, unit) in [0x4e2d, 0xd83c, 0xdf45].into_iter().enumerate() {
        heap.put_basic_array_element(id, i, unit);
    }
    let text = heap.char_array(id).unwrap();
    assert_eq!(text.iter().collect::<Vec<_>>(), [0x4e2d, 0xd83c, 0xdf45]);
    assert_eq!(text.get(3), None);
    let bytes = heap.create_basic_array(8, 3, 1).unwrap() as u32;
    let matrix = heap.create_reference_array(0, 1, 2, 5).unwrap() as u32;
    let object = heap.create_object(&Class::new()).unwrap() as u32;
    for other in [bytes, matrix, object] {
        assert!(heap.char_array(other).is_none());
    }
}

#[test]
fn string_pair_needs_two_ids_and_space_in_the_current_tlab() {
    let mut heap = Heap::with_limit(256 * 1024);
    let mut string = Class::new();
    string.instance_size = 8;
    string.id = 7;
    assert_eq!(
        heap.try_string_pair(&string, 0, 1, |_, _| unreachable!()),
        None
    );
    heap.create_basic_array(5, 3, 1).unwrap();
    let base = heap.roots.enter();
    for units in [&[][..], &[0xd800], &[0, 0xffff], &[1, 2, 3]] {
        let id = heap
            .try_string_pair(&string, 0, units.len() as u32, |heap, array| {
                heap.init_chars(array, 0, units);
            })
            .unwrap();
        assert_eq!(heap.instance_class(id), Some(7));
        let array = heap.raw_reference(id, 0).unwrap();
        assert_eq!(
            heap.char_array(array).unwrap().iter().collect::<Vec<_>>(),
            units
        );
        assert_eq!(heap.get_field_i32(id, 4), 0);
        assert!(heap.roots.temporary.ends_with(&[array, id]));
    }
    heap.roots.leave(base);
    let cursor = heap.local.cursor;
    assert_eq!(
        heap.try_string_pair(&string, 0, 2048, |_, _| unreachable!()),
        None
    );
    assert_eq!(heap.local.cursor, cursor);
}

#[test]
fn concurrent_sweep_joins_free_ranges_without_crossing_live_objects() {
    let mut heap = Heap::with_limit(512 * 1024);
    heap.enable_concurrent_gc().unwrap();
    let mut class = Class::new();
    class.id = 7;
    class.instance_size = 4;
    for _ in 0..2 {
        for _ in 0..9000 {
            heap.create_object(&class).unwrap();
        }
        // 同种数组的实际大小不同。保留中间的对象，检查两边的空闲段。
        for len in [1, 9, 17] {
            heap.create_basic_array(8, len, 1).unwrap();
        }
        let id = heap.create_object(&class).unwrap() as u32;
        heap.put_field_i32(id, 0, 42);
        heap.roots.temporary.push(id);
    }
    heap.standalone().collect().unwrap();
    assert_eq!(heap.free_bytes(), heap.capacity() - 16);
    assert_eq!(heap.live_ids(), heap.roots.temporary);
    for &id in &heap.roots.temporary {
        assert_eq!(heap.get_field_i32(id, 0), 42);
    }
    heap.roots.temporary.clear();
    heap.standalone().collect().unwrap();
    assert_eq!(heap.pool.lock().unwrap().blocks.largest(), heap.capacity());
}

#[test]
fn concurrent_sweep_preserves_unallocated_space_in_the_tlab() {
    let mut heap = Heap::with_limit(256 * 1024);
    heap.enable_concurrent_gc().unwrap();
    heap.create_basic_array(5, 3, 1).unwrap();
    let next = encode(heap.local.cursor);
    // 显式请求回收的线程会归还自己的空闲空间，其他线程的分配区应继续有效。
    heap.fork().standalone().collect().unwrap();
    assert_eq!(heap.collection_count(), 1);
    let mut string = Class::new();
    string.instance_size = 8;
    string.id = 7;
    let id = heap
        .try_string_pair(&string, 0, 1, |heap, array| {
            assert_eq!(array, next);
            heap.init_chars(array, 0, &[42]);
        })
        .unwrap();
    assert_eq!(heap.raw_reference(id, 0), Some(next));
    assert_eq!(heap.char_array(next).unwrap().iter().next(), Some(42));
}

#[test]
fn jit_allocation_returns_before_filling_the_heap() {
    let mut heap = Heap::with_limit(32);
    let space = Metaspace::create();
    let id = heap.jit_alloc(&space).basic_array(10, 2, 1).unwrap();
    assert_eq!(heap.free_bytes(), 16);
    for len in [2, 3, u32::MAX] {
        assert!(heap.jit_alloc(&space).basic_array(10, len, 1).is_err());
        assert_eq!(heap.collection_count(), 0);
        assert_eq!(heap.free_bytes(), 16);
        assert_eq!(heap.live_ids().len(), 1);
    }
    assert_eq!(heap.get_array_length(id as u32), 2);
}

#[test]
fn compaction_reclaims_tlab_gaps_between_pinned_objects_on_all_threads() {
    let mut a = Heap::with_limit(256 * 1024);
    let mut b = a.fork();
    let first = a.create_basic_array(10, 2, 1).unwrap() as u32;
    let second = b.create_basic_array(11, 1, 1).unwrap() as u32;
    let third = a.create_basic_array(8, 3, 1).unwrap() as u32;
    assert!(a.address(third as usize) < a.address(second as usize));
    b.put_array_element(second, 0, u64::MAX);
    a.put_array_element(third, 1, 99);
    let old = b.address(second as usize);
    a.roots.temporary.extend([second, third]);
    a.standalone().collect().unwrap();
    assert_eq!(a.capacity() - a.free_bytes(), 32);
    assert_eq!(a.address(third as usize), 16);
    assert_eq!(b.address(second as usize), old);
    let x = a.create_basic_array(10, 2, 1).unwrap() as u32;
    let y = b.create_basic_array(10, 2, 1).unwrap() as u32;
    assert_ne!(x, y);
    assert_eq!(x, first);
    assert_ne!(first, second);
    assert_eq!(a.live_ids().len(), 4);
    assert_eq!(b.get_array_element(second, 0).1, Some(u64::MAX));
    assert_eq!(a.get_array_element(third, 1).1, Some(99));
    assert_eq!(a.get_array_element(y, 0).1, Some(0));
}

#[test]
fn oversized_allocation_leaves_heap_usable() {
    let mut heap = Heap::create();
    for len in [DEFAULT_HEAP_SIZE as u32, 1 << 29, u32::MAX] {
        assert!(matches!(
            heap.create_basic_array(11, len, 1),
            Err(Throwable::Error(JvmError::OutOfMemoryError { .. }))
        ));
    }
    let id = heap.create_basic_array(11, 1, 1).unwrap();
    assert_eq!(heap.get_array_length(id as u32), 1);
}
