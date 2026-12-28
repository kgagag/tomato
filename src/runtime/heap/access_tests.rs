use super::*;
use crate::common::value::StackFrameValue::{Int, Long, Reference};
use crate::native::native_unsafe::atomic_write;
use std::sync::Barrier;
use std::time::{Duration, Instant};

#[test]
fn outer_array_tags_require_exact_registered_component_and_rank() {
    let mut heap = Heap::with_limit(512);
    assert_eq!(heap.outer_array_tag(7, 12, 1), None);
    let refs = heap.create_reference_array(7, 1, 2, 12).unwrap() as u32;
    let ints = heap.create_reference_array(0, 1, 2, 10).unwrap() as u32;
    let deeper = heap.create_reference_array(7, 1, 3, 12).unwrap() as u32;
    assert_eq!(heap.outer_array_tag(7, 12, 1), Some(heap.header(refs)));
    assert_eq!(heap.outer_array_tag(7, 12, 2), Some(heap.header(deeper)));
    assert_eq!(heap.outer_array_tag(0, 10, 1), Some(heap.header(ints)));
    assert_eq!(heap.outer_array_tag(0, 11, 1), None);
    assert_eq!(heap.outer_array_tag(8, 12, 1), None);
    assert_eq!(heap.outer_array_tag(UNRESOLVED_COMPONENT, 12, 1), None);
    assert_eq!(heap.outer_array_tag(7, 12, 255), None);
}

#[test]
fn publication_exposes_initialized_header_and_array_layout() {
    let mut writer = Heap::with_limit(512);
    let reader = writer.fork();
    let start = Barrier::new(2);
    // 读线程只通过起始位图发现新对象，不能依赖发送 ID 的锁来同步初始化。
    std::thread::scope(|scope| {
        let ready = &start;
        scope.spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            ready.wait();
            loop {
                for id in 1..reader.reference_limit() {
                    if !reader.is_published(id as u32) {
                        continue;
                    }
                    let id = id as u32;
                    let pos = reader.address(id as usize);
                    assert_eq!(pos % 8, 0);
                    assert!(!reader.wide.contains(pos / 8));
                    assert!(!reader.wide.contains(pos / 8 + 1));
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
            assert!(!heap.wide.contains(0));
            assert_eq!(heap.wide.contains(1), kind != 10);
            for i in 0..len as usize {
                assert_eq!(heap.get_basic_array_element(id as u32, i), (kind, Some(0)));
                heap.put_basic_array_element(id as u32, i, u64::MAX);
            }
            heap.standalone().collect().unwrap();
            assert!(!heap.is_published(id as u32));
            assert!(!heap.wide.contains(0) && !heap.wide.contains(1));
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

#[test]
fn user_fields_fill_three_words_and_survive_clone_and_gc() {
    use crate::classfile::class::ConstantPoolInfo::{Unusable, Utf8};
    use crate::classloader::class_loader::{get_field, parse_method_field};
    use std::io::Cursor;

    // int age, int score, long balance, String name
    let mut class = Class::new();
    class.id = 1;
    let mut pool = vec![Unusable];
    let mut fields = Vec::new();
    for (name, ty) in [
        ("age", "I"),
        ("score", "I"),
        ("balance", "J"),
        ("name", "Ljava/lang/String;"),
    ] {
        let i = pool.len() as u8;
        pool.extend([Utf8(name.into()), Utf8(ty.into())]);
        fields.extend([0, 0, 0, i, 0, i + 1, 0, 0]);
    }
    class.field_info = get_field(&pool, 4, &mut Cursor::new(fields), "User").unwrap();
    parse_method_field(&mut class, &mut HashMap::new()).unwrap();
    let age = class.field_info["age"].offset;
    let score = class.field_info["score"].offset;
    let balance = class.field_info["balance"].offset;
    let name = class.field_info["name"].offset;
    assert_eq!(instance_bytes(&class), 24);
    assert_eq!(OBJECT_HEADER_SIZE + balance, 8);
    assert_eq!(class.field_info["balance"].field_index, 2);
    for concurrent in [false, true] {
        let mut heap = Heap::with_limit(512);
        if concurrent {
            heap.enable_concurrent_gc().unwrap();
        }
        let user = heap.create_object(&class).unwrap() as u32;
        let string = heap.create_object(&Class::new()).unwrap() as u32;
        heap.put_field_i32(user, age, -1);
        heap.put_field_i32(user, score, 100);
        heap.put_field_i64(user, balance, i64::MIN);
        heap.put_field_reference(user, name, string);
        let copy = heap.clone_instance(user, &class).unwrap() as u32;
        let hash = heap.identity_hash(string);
        heap.roots.temporary.push(copy);
        heap.standalone().collect().unwrap();
        assert_eq!(heap.capacity() - heap.free_bytes(), 24 + 8);
        assert_eq!(heap.instance_class(copy), Some(1));
        assert_eq!(heap.get_field_i32(copy, age), -1);
        assert_eq!(heap.get_field_i32(copy, score), 100);
        assert_eq!(heap.get_field_i64(copy, balance), i64::MIN);
        let moved = heap.get_field_ptr(copy, name).unwrap();
        assert_eq!(moved, if concurrent { string } else { user });
        assert_eq!(heap.identity_hash(moved), hash);
        assert_eq!(heap.instance_class(moved), Some(0));
    }
}

#[test]
fn packed_array_header_preserves_all_class_ids_and_dimensions() {
    let mut heap = Heap::with_limit(512);
    for component in [0, u32::MAX >> CLASS_SHIFT, UNRESOLVED_COMPONENT] {
        for rank in [1, 255] {
            let before = heap.free_bytes();
            let id = heap.create_reference_array(component, 2, rank, 12).unwrap() as u32;
            assert_eq!(before - heap.free_bytes(), 16);
            heap.put_reference_array_element(id, 0, id.into());
            assert_eq!(heap.get_array_info(id), (Some(component), 12, rank));
            assert_eq!(heap.get_reference_array_element(id, 0), Some(id.into()));
            assert_eq!(heap.get_array_length(id), 2);
        }
    }
    let matrix = heap.create_reference_array(0, 2, 255, 11).unwrap() as u32;
    assert_eq!(heap.get_array_info(matrix), (None, 11, 255));
    heap.standalone().collect().unwrap();
    assert_eq!(heap.free_bytes(), heap.capacity());
}

#[test]
fn starts_across_bitmap_pages_and_pinned_references_survive_gc() {
    for concurrent in [false, true] {
        let mut heap = Heap::with_limit(PAGE_SIZE * 32);
        if concurrent {
            heap.enable_concurrent_gc().unwrap();
        }
        assert!(!heap.is_published(1));
        let first = heap.create_basic_array(10, 1, 1).unwrap();
        assert_eq!(heap.address(first), 0);
        assert!(!heap.is_published(PAGE_SIZE as u32));
        heap.roots.temporary.push(first as u32);
        for _ in 2..PAGE_SIZE {
            heap.create_basic_array(8, 0, 1).unwrap();
        }
        let last = heap.create_basic_array(10, 1, 1).unwrap();
        assert_eq!(last, PAGE_SIZE + 1);
        heap.put_basic_array_element(last as u32, 0, 42);
        heap.roots.temporary.push(last as u32);
        heap.standalone().collect().unwrap();
        assert_eq!(heap.live_ids(), [first as u32, last as u32]);
        assert_eq!(heap.get_basic_array_element(last as u32, 0).1, Some(42));
        assert_eq!(heap.address(first), 0);
        assert!(!heap.is_published(2 * PAGE_SIZE as u32));
    }
}

#[test]
fn compressed_reference_uses_all_32_bits_and_reserves_null() {
    for n in [1, 2, (1 << 29) + 1, 1 << 31, u32::MAX] {
        let start = decode(n);
        assert_eq!(encode(start), n);
        assert_eq!(start, (n as usize - 1) * 8);
    }
    assert_eq!(decode(u32::MAX) + 8, MAX_HEAP - 8);
}

#[test]
fn stack_rewrite_preserves_aliases_numbers_and_moved_hashes_across_regions() {
    let mut heap = Heap::with_limit(regions::REGION * 3);
    let space = Metaspace::create();
    let mut stack = [StackFrame::new(
        0,
        2,
        3,
        vec![],
        "probe".into(),
        "()V".into(),
        "Test".into(),
    )];
    heap.create_basic_array(8, regions::REGION as u32, 1)
        .unwrap();
    let src = heap.create_reference_array(0, 2, 1, 12).unwrap() as u32;
    let leaf = heap.create_basic_array(11, 2, 1).unwrap() as u32;
    heap.put_array_element(leaf, 1, 0x1234_5678_9abc_def0);
    heap.put_reference_array_element(src, 0, src.into());
    heap.put_reference_array_element(src, 1, leaf.into());
    let hash = heap.identity_hash(leaf);
    stack[0].op_stack.push(Reference(src));
    stack[0].local = vec![Reference(src), Int(src as i32), Reference(leaf)];
    heap.collect_stack(&mut stack, &space).unwrap();
    let Reference(moved) = stack[0].op_stack[0] else {
        panic!()
    };
    assert_ne!(src, moved);
    assert_eq!(heap.address(moved as usize), 0);
    let next = heap.get_reference_array_element(moved, 1).unwrap() as u32;
    assert_eq!(
        stack[0].local,
        [Reference(moved), Int(src as i32), Reference(next)]
    );
    assert_eq!(
        heap.get_reference_array_element(moved, 0),
        Some(moved.into())
    );
    assert_eq!(heap.identity_hash(next), hash);
    assert_eq!(
        heap.get_array_element(next, 1).1,
        Some(0x1234_5678_9abc_def0)
    );
    assert!(!heap.is_published(src));
}

#[test]
fn fill_holes_before_pinned_roots_and_reuse_the_relocated_space() {
    let mut heap = Heap::with_limit(128);
    let dead = heap.create_basic_array(10, 2, 1).unwrap() as u32;
    let fixed = heap.create_reference_array(0, 1, 1, 12).unwrap() as u32;
    let child = heap.create_basic_array(10, 2, 1).unwrap() as u32;
    heap.put_basic_array_element(child, 0, 73);
    heap.put_reference_array_element(fixed, 0, child.into());
    heap.roots.temporary.push(fixed);
    heap.standalone().collect().unwrap();
    assert_eq!(
        heap.get_reference_array_element(fixed, 0),
        Some(dead.into())
    );
    assert_eq!(heap.get_basic_array_element(dead, 0).1, Some(73));
    assert!(!heap.is_published(child));
    assert_eq!(heap.pool.lock().unwrap().blocks.largest(), 96);
}

#[test]
fn small_hole_skips_large_array_then_fits_a_later_child() {
    let mut heap = Heap::with_limit(256);
    let hole = heap.create_basic_array(10, 2, 1).unwrap() as u32;
    let root = heap.create_reference_array(0, 2, 2, 10).unwrap() as u32;
    let large = heap.create_basic_array(10, 8, 1).unwrap() as u32;
    let small = heap.create_basic_array(10, 2, 1).unwrap() as u32;
    heap.put_basic_array_element(large, 7, 17);
    heap.put_basic_array_element(small, 0, 23);
    heap.put_reference_array_element(root, 0, large.into());
    heap.put_reference_array_element(root, 1, small.into());
    heap.roots.temporary.push(root);
    // 第一次把小数组移进洞中，第二次原地保留，且必须清理刚分配的死对象。
    for _ in 0..2 {
        let dead = heap.create_basic_array(11, 1, 1).unwrap() as u32;
        heap.standalone().collect().unwrap();
        assert!(!heap.is_published(dead));
        assert_eq!(
            heap.get_reference_array_element(root, 0),
            Some(large.into())
        );
        assert_eq!(heap.get_reference_array_element(root, 1), Some(hole.into()));
        assert_eq!(heap.get_basic_array_element(large, 7).1, Some(17));
        assert_eq!(heap.get_basic_array_element(hole, 0).1, Some(23));
    }
}

#[test]
fn reclaimed_span_between_pins_is_zeroed_without_disturbing_either_neighbor() {
    let mut heap = Heap::with_limit(2048);
    let left = heap.create_basic_array(11, 1, 1).unwrap() as u32;
    let dead = heap.create_basic_array(11, 96, 1).unwrap() as u32;
    let right = heap.create_basic_array(11, 1, 1).unwrap() as u32;
    heap.put_basic_array_element(left, 0, 123);
    heap.put_basic_array_element(right, 0, 456);
    for i in 0..96 {
        heap.put_basic_array_element(dead, i, u64::MAX);
    }
    heap.roots.temporary.extend([left, right]);
    heap.standalone().collect().unwrap();
    assert_eq!(heap.live_ids(), [left, right]);
    let ints = heap.create_basic_array(10, 192, 1).unwrap() as u32;
    assert_eq!(ints, dead);
    for i in 0..192 {
        assert_eq!(heap.get_basic_array_element(ints, i).1, Some(0));
    }
    assert_eq!(heap.get_basic_array_element(left, 0).1, Some(123));
    assert_eq!(heap.get_basic_array_element(right, 0).1, Some(456));
}

#[test]
#[ignore = "requires 32 GiB of virtual address space"]
fn high_address_relocation_and_wide_unsafe_offsets() {
    let mut heap = Heap::with_limit(MAX_HEAP);
    let space = Metaspace::create();
    let mut stack = [StackFrame::new(
        0,
        2,
        1,
        vec![],
        "high".into(),
        "()V".into(),
        "Test".into(),
    )];
    // 给分配器只留最后一个槽，直接验证 u32::MAX。无需写满前面的 32 GiB。
    {
        let mut pool = heap.pool.lock().unwrap();
        pool.blocks = FreeList::default();
        pool.blocks.release(heap.capacity() - 8, 8);
    }
    let end = heap.create_basic_array(8, 0, 1).unwrap() as u32;
    assert_eq!(end, u32::MAX);
    assert_eq!(heap.address(end as usize), MAX_HEAP - 16);
    let hash = heap.identity_hash(end);
    stack[0].op_stack.push(Reference(end));
    heap.collect_stack(&mut stack, &space).unwrap();
    assert_eq!(stack[0].op_stack, [Reference(1)]);
    assert_eq!(heap.identity_hash(1), hash);
    assert!(!heap.is_published(end));

    let index = 1 << 30;
    let a = heap.create_basic_array(10, index + 1, 1).unwrap() as u32;
    let offset = (1u64 << 32) + u64::from(ARRAY_HEADER_SIZE);
    assert_eq!(
        atomic_write(
            &mut heap,
            &space,
            a,
            offset,
            "compareAndSwapInt",
            Some(Int(0)),
            Int(43)
        )
        .unwrap(),
        Some(true)
    );
    assert_eq!(heap.get_basic_array_element(a, index as usize).1, Some(43));
    assert_eq!(heap.get_basic_array_element(a, 0).1, Some(0));
    assert!(atomic_write(
        &mut heap,
        &space,
        a,
        offset + 4,
        "compareAndSwapInt",
        Some(Int(0)),
        Int(1)
    )
    .is_err());
}
