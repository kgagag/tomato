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
                for id in 1..reader.address_map.len() {
                    if reader
                        .address_map
                        .get(id)
                        .is_none_or(|slot| slot.load(Acquire) == 0)
                    {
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
            assert_eq!(heap.address_map[id].load(Acquire), 0);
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
        heap.roots.temporary.push(copy);
        heap.standalone().collect().unwrap();
        assert_eq!(heap.capacity() - heap.free_bytes(), 24 + 8);
        assert_eq!(heap.instance_class(copy), Some(1));
        assert_eq!(heap.get_field_i32(copy, age), -1);
        assert_eq!(heap.get_field_i32(copy, score), 100);
        assert_eq!(heap.get_field_i64(copy, balance), i64::MIN);
        assert_eq!(heap.get_field_ptr(copy, name), Some(string));
        assert_eq!(heap.instance_class(string), Some(0));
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
fn address_pages_grow_only_when_needed_and_ids_keep_working_after_gc() {
    for concurrent in [false, true] {
        let mut heap = Heap::with_limit(PAGE_SIZE * 32);
        if concurrent {
            heap.enable_concurrent_gc().unwrap();
        }
        assert!(heap.address_map.get(1).is_none());
        let first = heap.create_basic_array(10, 1, 1).unwrap();
        assert_eq!(heap.address(first), 0);
        assert!(heap.address_map.get(PAGE_SIZE).is_none());
        heap.roots.temporary.push(first as u32);
        for _ in 2..PAGE_SIZE {
            heap.create_basic_array(8, 0, 1).unwrap();
        }
        let last = heap.create_basic_array(10, 1, 1).unwrap();
        assert_eq!(last, PAGE_SIZE);
        heap.put_basic_array_element(last as u32, 0, 42);
        heap.roots.temporary.push(last as u32);
        heap.standalone().collect().unwrap();
        assert_eq!(heap.live_ids(), [first as u32, last as u32]);
        assert_eq!(heap.get_basic_array_element(last as u32, 0).1, Some(42));
        assert_eq!(heap.address(first), 0);
        assert!(heap.address_map.get(2 * PAGE_SIZE).is_none());
    }
}
