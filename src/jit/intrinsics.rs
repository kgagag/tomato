//! 标准库内建函数的运行时实现和命中统计。
use super::{Metaspace, MethodIndex, Runtime};
use crate::runtime::heap::Heap;

impl Metaspace {
    pub(crate) fn count_intrinsic(&self, target: MethodIndex, success: bool) {
        let stats = self.code.intrinsic_counts.get_or_init(Default::default);
        let mut counts = stats.lock().unwrap();
        counts.entry(target).or_default()[usize::from(!success)] += 1;
    }

    pub fn report_intrinsics(&self) {
        if let Some(stats) = self.code.intrinsic_counts.get() {
            let counts = stats.lock().unwrap();
            let mut rows: Vec<_> = counts.iter().collect();
            rows.sort_unstable_by_key(|(id, _)| (id.class_id, id.method_id));
            for (&id, [hits, misses]) in rows {
                let m = self.method_at(id);
                eprintln!(
                    "[intrinsic] hits={hits} fallback={misses} {}.{}{}",
                    m.class_name, m.method_name, m.descriptor
                );
            }
        }
    }
}

// 仅在显式开启统计时插入调用。使用执行线程的运行时，后台编译和多线程共用同一份机器码。
pub(super) extern "C" fn count(runtime: &Runtime, class_id: u32, method: u32, ok: u32) {
    runtime.space.count_intrinsic(
        MethodIndex {
            class_id,
            method_id: method as u16,
        },
        ok != 0,
    );
}

// 限制无安全点的工作量。返回 -1 表示尚未产生副作用，回到原 Java 方法。
pub(super) extern "C" fn array_equals(heap: &Heap, a: u32, b: u32, kind: u32) -> i32 {
    let valid = |id| {
        id == 0
            || (heap.is_published(id)
                && heap
                    .array_view(id)
                    .is_some_and(|v| u32::from(v.kind) == kind))
    };
    if a == 0 || b == 0 {
        return if valid(a) && valid(b) {
            i32::from(a == b)
        } else {
            -1
        };
    }
    if !heap.is_published(a) || !heap.is_published(b) {
        return -1;
    }
    let (Some(x), Some(y)) = (heap.array_view(a), heap.array_view(b)) else {
        return -1;
    };
    if u32::from(x.kind) != kind || y.kind != x.kind {
        return -1;
    }
    if a == b {
        return 1;
    }
    if x.len != y.len {
        return 0;
    }
    if x.len > 65536 {
        return -1;
    }
    i32::from(x.primitive_equals(&y))
}

pub(super) extern "C" fn array_fill(heap: &Heap, id: u32, bits: u64, kind: u32) -> i32 {
    if id == 0 || !heap.is_published(id) {
        return 0;
    }
    let Some(array) = heap.array_view(id) else {
        return 0;
    };
    if u32::from(array.kind) != kind || array.len > 65536 {
        return 0;
    }
    array.fill_primitive(bits);
    1
}

// 类镜像只缓存到当前机器码调用结束。数组仍走完整的组件类型和加载器检查。
pub(super) extern "C" fn get_class(heap: &Heap, runtime: &mut Runtime, id: u32) -> u32 {
    if id == 0 || !heap.is_published(id) {
        return 0;
    }
    if let Some(class) = heap.instance_class(id) {
        if let Some((cached, mirror)) = runtime.last_class {
            if class == cached {
                return mirror;
            }
        }
        let layout = &runtime.space.classes[class as usize];
        if let Some(mirror) = heap.class_mirror(layout.loader, &layout.class_name) {
            runtime.last_class = Some((class, mirror));
            return mirror;
        }
        return 0;
    }
    super::runtime::cached_class(heap, runtime.space, id).unwrap_or(0)
}

// 不分配对象头空间。只在同一段无 GC 的执行期间复用刚查询过的身份哈希。
pub(super) extern "C" fn identity_hash(heap: &Heap, runtime: &mut Runtime, id: u32) -> i32 {
    if id == 0 {
        return 0;
    }
    if runtime.last_hash.0 == id {
        return runtime.last_hash.1;
    }
    let hash = heap.identity_hash(id);
    runtime.last_hash = (id, hash);
    hash
}

// 只在可用空间足够时分配，不在机器码内部触发 GC。需登记终结器的对象交给 native。
pub(super) extern "C" fn clone_object(
    heap: &mut Heap,
    runtime: &Runtime,
    id: u32,
    array: u32,
) -> u32 {
    use crate::interpreter::instructions::opcode_instanceof::matches_reference;
    if id == 0 || !heap.is_published(id) {
        return 0;
    }
    let space = runtime.space;
    if array != 0 {
        if !heap.is_array(id as usize) {
            return 0;
        }
        let (component, kind, rank) = heap.get_array_info(id);
        let len = heap.get_array_length(id);
        if len > 65536 || component == Some(crate::runtime::heap::UNRESOLVED_COMPONENT) {
            return 0;
        }
        let mut alloc = heap.jit_alloc(space);
        let result = if rank == 1 && kind != 12 {
            alloc.basic_array(kind, len, rank)
        } else {
            alloc.reference_array(component.unwrap_or(0), len, rank, kind)
        };
        let Ok(copy) = result else {
            return 0;
        };
        heap.copy_array(id, 0, copy as u32, 0, len as usize);
        return copy as u32;
    }
    let Some(class) = heap.instance_class(id) else {
        return 0;
    };
    let layout = &space.classes[class as usize];
    if layout.has_finalizer
        || !matches!(
            matches_reference(id, "java/lang/Cloneable", heap, space),
            Ok(true)
        )
    {
        return 0;
    }
    heap.jit_alloc(space)
        .clone_instance(id, layout)
        .unwrap_or(0) as u32
}

// 有效的 hash 是零扩展的 32 位值，-1 留给异常布局和需要安全点的大数组。
pub(super) extern "C" fn string_hash(heap: &Heap, id: u32, value: u32, hash: u32) -> i64 {
    let Some(text) = heap
        .raw_reference(id, value)
        .and_then(|v| heap.char_array(v))
    else {
        return -1;
    };
    if text.len > 65536 {
        return -1;
    }
    let h = text.java_hash();
    if text.len != 0 {
        heap.put_field_i32(id, hash, h);
    }
    i64::from(h as u32)
}

// 有余量时直接追加，容量不足和异常参数留给原方法。检查完所有参数才开始写入。
pub(super) extern "C" fn append(
    heap: &Heap,
    builder: u32,
    arg: u32,
    value: u32,
    count: u32,
    mode: u32,
    string_value: u32,
) -> u32 {
    use super::concat::{decimal, Part};
    let Some(dst) = heap.raw_reference(builder, value) else {
        return 0;
    };
    let Some(buffer) = heap.char_array(dst) else {
        return 0;
    };
    let pos = heap.get_field_i32(builder, count) as usize;
    let Some(available) = buffer.len.checked_sub(pos) else {
        return 0;
    };
    let mut buf = [0u16; 11];
    let len = if mode == Part::Text as u32 && arg != 0 {
        let Some(src) = heap.raw_reference(arg, string_value) else {
            return 0;
        };
        let Some(text) = heap.char_array(src) else {
            return 0;
        };
        if text.len > available || text.len > 65536 {
            return 0;
        }
        heap.copy_array(src, 0, dst, pos, text.len);
        text.len
    } else {
        let units = if mode == Part::Text as u32 {
            &[110u16, 117, 108, 108][..] // null
        } else if mode == Part::Unit as u32 {
            buf[0] = arg as u16;
            &buf[..1]
        } else {
            let n = decimal(arg as i32, &mut buf);
            &buf[..n]
        };
        if units.len() > available {
            return 0;
        }
        buffer.write_units(pos, units);
        units.len()
    };
    heap.put_field_i32(builder, count, (pos + len) as i32);
    1
}

// 返回值按有符号扩展，超出 int 范围的值表示必须回退。
pub(super) extern "C" fn string_compare(
    heap: &Heap,
    a: u32,
    b: u32,
    value: u32,
    equals: u32,
) -> i64 {
    let miss = i64::MAX;
    if a == b {
        return i64::from(equals);
    }
    if b != 0 && !heap.is_published(b) {
        return miss;
    }
    if b == 0 || heap.instance_class(a) != heap.instance_class(b) {
        return if equals != 0 { 0 } else { miss };
    }
    let chars = |obj| heap.char_array(heap.raw_reference(obj, value)?);
    let (Some(x), Some(y)) = (chars(a), chars(b)) else {
        return miss;
    };
    if equals != 0 && x.len != y.len {
        return 0;
    }
    if x.len.min(y.len) > 65536 {
        return miss;
    }
    let diff = x.java_compare(y);
    if equals != 0 {
        i64::from(diff == 0)
    } else {
        i64::from(diff)
    }
}
