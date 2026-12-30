use super::*;
use crate::classloader::class_loader::register_class;
use std::sync::atomic::Ordering;

#[test]
fn refills_respect_stack_depth_and_gc_requests() {
    let space = Metaspace::create();
    let mut heap = Heap::with_limit(4096);
    let mut rt = Runtime::new(&mut heap, &space);
    assert_eq!(refill_calls(&heap, &mut rt, 0), 0);
    assert_eq!(rt.missed, Some("depth"));
    assert_eq!(refill_calls(&heap, &mut rt, 1), CALL_BUDGET - 1);
    heap.roots.world.requested.store(true, Ordering::Release);
    assert_eq!(refill_calls(&heap, &mut rt, 1), 0);
    assert!(rt.safepoint);
    assert_eq!(rt.call_refills, 1);
}

#[test]
fn reused_object_id_does_not_reuse_a_type_check() {
    let mut space = Metaspace::create();
    // 分配区只容纳一个对象，回收后立即复用同一位置。
    let mut heap = Heap::with_limit(256);
    let instance = |name: &str, heap: &mut Heap, space: &mut Metaspace| {
        let mut class = Class::new();
        class.class_name = name.into();
        let id = register_class(class, heap, space).unwrap();
        heap.create_object(&space.classes[id]).unwrap() as u32
    };
    let check = TypeCheck::new("A", Loader::Application);
    let first = instance("A", &mut heap, &mut space);
    assert_eq!(check.matches(first, &heap, &space), Some(true));
    let marked = crate::memory::bitmap::Bitmap::new(heap.id_limit());
    heap.compact(&marked, &marked, &heap.fields.lock().unwrap());
    let second = instance("B", &mut heap, &mut space);
    assert_eq!(second, first);
    assert_eq!(check.matches(second, &heap, &space), Some(false));
}

#[test]
fn type_cache_follows_class_identity_and_definition_changes() {
    let mut space = Metaspace::create();
    let mut heap = Heap::with_limit(4096);
    let mut child = Class::new();
    child.class_name = "Child".into();
    child.constant_pool = vec![Cp::Unusable, Cp::Class(2), Cp::Utf8("Parent".into())];
    child.interfaces.push(1);
    let class = register_class(child, &mut heap, &mut space).unwrap();
    let obj = heap.create_object(&space.classes[class]).unwrap() as u32;
    let array = heap.create_basic_array(10, 1, 1).unwrap() as u32;
    let check = TypeCheck::new("LMarker;", Loader::Application);
    space
        .unloaded_parents
        .get_mut()
        .insert("Parent".into(), ["Marker".to_string()].into());
    assert_eq!(check.descriptor(obj, &heap, &space), Some(true));
    assert_eq!(check.descriptor(array, &heap, &space), Some(false));
    assert_eq!(check.descriptor(obj, &heap, &space), Some(true));

    // 模拟另一线程显式定义 Parent，第一次只读解析的接口列表不再有效。
    let mut parent = Class::new();
    parent.class_name = "Parent".into();
    register_class(parent, &mut heap, &mut space).unwrap();
    space.definitions.fetch_add(1, Ordering::Release);
    assert_eq!(check.descriptor(obj, &heap, &space), Some(false));
    assert_eq!(check.descriptor(obj, &heap, &space), Some(false));
}
