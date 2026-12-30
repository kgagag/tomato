use super::*;
pub(super) fn heap_roots(heap: &Heap, roots: &mut Vec<u32>) {
    roots.extend(heap.roots.world.emergency.get().copied());
    // 在支持类卸载前，类镜像及发起过解析的加载器都保活。
    for (&loader, mirrors) in heap.class_pool.lock().unwrap().iter() {
        if let crate::classloader::loader::Loader::User(id) = loader {
            roots.push(id);
        }
        roots.extend(mirrors.values().copied());
    }
    roots.extend(heap.roots.world.literals.lock().unwrap().iter().copied());
}

pub(super) fn trace(
    heap: &Heap,
    id: u32,
    fields: &HashMap<u32, GcFields>,
    references: Option<&mut References<'_>>,
    clear_soft: bool,
    mut visit: impl FnMut(u32),
) {
    if let Some(class) = heap.trace_array_or_class(id, &mut visit) {
        let layout = &fields[&class];
        let mut skip = None;
        if let Some(refs) = references {
            let pending = match layout.kind {
                ReferenceKind::Weak => Some(&mut refs.weak),
                ReferenceKind::Soft if clear_soft => Some(&mut refs.weak),
                ReferenceKind::Phantom => Some(&mut refs.phantoms),
                // 已入队的终结目标在回调结束前按强引用追踪，哪怕此时又触发 GC。
                ReferenceKind::Final
                    if heap
                        .raw_reference(id, refs.class.field_info["next"].offset)
                        .is_none() =>
                {
                    Some(&mut refs.finalizers)
                }
                _ => None,
            };
            if let Some(list) = pending {
                skip = Some(refs.referent);
                list.push(id);
            }
        }
        for &offset in &layout.offsets {
            if Some(offset) == skip {
                continue;
            }
            if let Some(child) = heap.raw_reference(id, offset) {
                visit(child);
            }
        }
    }
}

pub(super) fn full_gc(
    heap: &Heap,
    roots: Vec<u32>,
    pins: &Bitmap,
    mut references: Option<References<'_>>,
    null_queue: Option<u32>,
    clear_soft: bool,
) -> crate::runtime::heap::Forwarding {
    let before = heap.capacity() - heap.free_bytes();
    let mut queue = VecDeque::new();
    let mut marked = Bitmap::new(heap.id_limit());
    let mut live = 0;
    let mut enqueue = |id: u32, queue: &mut VecDeque<u32>| {
        if id != 0 && marked.insert_exclusive(id as usize) {
            live += 1;
            queue.push_back(id);
        }
    };
    let fields = heap.fields.lock().unwrap();
    for root in roots {
        enqueue(root, &mut queue);
    }

    while let Some(id) = queue.pop_front() {
        trace(
            heap,
            id,
            &fields,
            references.as_mut(),
            clear_soft,
            |child| enqueue(child, &mut queue),
        );
    }
    if let Some(refs) = references {
        live += refs.process(heap, &fields, &marked, null_queue, clear_soft);
    }
    drop(queue);
    // 引用处理可能刚在监视器表挂上新的一批 pending 链。
    let mut pending = Vec::new();
    heap.roots.world.threads.gc_roots(&mut pending);
    for id in pending {
        pins.insert(id as usize);
    }
    let moved = heap.compact(&marked, pins, &fields);
    if heap.trace_gc {
        eprintln!(
            "[Full GC #{}] {} -> {} bytes, Xmx={}, live={}, thread={}",
            heap.collection_count(),
            before,
            heap.capacity() - heap.free_bytes(),
            heap.capacity(),
            live,
            thread::current().name().unwrap_or("unknown")
        );
    }
    moved
}
