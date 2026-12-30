//! 机器码复用解释器的堆布局和类型检查。这里只保存类编号、描述符和字段偏移。
use super::{
    calls::Pending,
    slots::{pack, Kind, SLOTS},
    Cached, Dependency, MethodIndex, State,
};
use crate::{
    classfile::class::{Class, ConstantPoolInfo as Cp, FieldAccessFlag as Flag, InvocationKind},
    classloader::loader::Loader,
    common::param::DataType,
    interpreter::instructions::{opcode_field, opcode_instanceof},
    runtime::{heap::Heap, metaspace::Metaspace},
};

const CALL_BUDGET: u32 = 32_768;

mod field;
mod operation;
pub(super) use field::Field;

// 机器码只在本次调用内使用这些指针，GC 压缩后会从堆重新取得。
#[repr(C)]
pub(super) struct Runtime<'a> {
    pub reference_base: *const std::sync::atomic::AtomicU64,
    pub starts: *const std::sync::atomic::AtomicU64,
    pub max_id: u32,
    pub epoch: usize,
    pub split_count: *const std::sync::atomic::AtomicU32,
    pub marking: *const std::sync::atomic::AtomicU32,
    pub definitions: &'a std::sync::atomic::AtomicUsize,

    pub monitor: &'a std::sync::atomic::AtomicU64,
    pub thread_object: u32,
    pub last_class: Option<(u32, u32)>,
    pub last_hash: (u32, i32),
    pub resume: u32,
    pub recursion_left: u32,
    pub calls_left: u32,
    pub cache: &'a [Cached],
    pub methods: &'a [Vec<State>],
    pub pending: Vec<Pending<'a>>,
    pub links_left: usize,
    pub direct: &'a [super::calls::Direct; super::calls::ENTRIES],
    pub typed_calls: u64,
    pub missed: Option<&'static str>,
    pub promote: Option<usize>,
    pub space: &'a Metaspace,
    pub tier: Option<&'a super::tiered::Tier>,
    pub polls: u64,
    pub call_refills: u64,
    pub safepoint: bool,
}

impl<'a> Runtime<'a> {
    pub fn new(heap: &mut Heap, space: &'a Metaspace) -> Self {
        Self {
            reference_base: heap.jit_reference_base(),
            starts: heap.jit_starts(),
            max_id: (heap.reference_limit() - 1) as u32,
            epoch: heap.tlab_epoch(),
            split_count: &heap.split_count,
            marking: heap
                .concurrent()
                .map_or(std::ptr::null(), |gc| &gc.marker.active),
            definitions: &space.definitions,

            monitor: space.threads.monitor_slot(),
            thread_object: 0,
            last_class: None,
            last_hash: (0, 0),
            resume: 0,
            recursion_left: 0,
            calls_left: CALL_BUDGET,
            cache: &[],
            methods: &[],
            pending: Vec::new(),
            links_left: 0,
            direct: &super::calls::EMPTY,
            typed_calls: 0,
            missed: None,
            promote: None,
            space,
            tier: None,
            polls: 0,
            call_refills: 0,
            safepoint: false,
        }
    }
}

// 正在使用的机器栈帧还没有交出 GC 根。这里只查询请求，不能直接暂停或搬迁。
// 返回扣除本次调用后的余额。深度耗尽仍要交回解释器，不能补充栈空间。
pub(super) extern "C" fn refill_calls(heap: &Heap, rt: &mut Runtime<'_>, depth: u32) -> u32 {
    if depth == 0 {
        rt.missed = Some("depth");
        return 0;
    }
    if heap.roots.needs_poll() {
        rt.safepoint = true;
        rt.missed = Some("budget");
        return 0;
    }
    rt.call_refills += 1;
    CALL_BUDGET - 1
}

// 循环预算耗尽时只查询请求。此时父调用还可能持有堆地址，绝不能在这里暂停。
pub(super) extern "C" fn poll(heap: &Heap, runtime: &mut Runtime<'_>, optimized: i32) -> i32 {
    runtime.polls += 1;
    runtime.safepoint = heap.roots.needs_poll();
    i32::from(
        runtime.safepoint
            || optimized == 0
                && runtime
                    .tier
                    .is_some_and(|tier| tier.hot(super::LOOP_BUDGET as u32)),
    )
}

// 缓存静态字段的存储位置，每次执行 getstatic 仍读当前值。
pub(super) type StaticField = std::sync::Arc<crate::classfile::static_value::StaticValue>;

pub(super) enum CallTarget {
    Fixed(MethodIndex),
    Dispatch {
        caller: usize,
        index: usize,
        kind: InvocationKind,
    },
}

impl CallTarget {
    fn resolve(&self, space: &Metaspace, heap: &Heap, receiver: u32) -> Option<MethodIndex> {
        let (caller, index, kind) = match *self {
            Self::Fixed(target) => return Some(target),
            Self::Dispatch {
                caller,
                index,
                kind,
            } => (caller, index, kind),
        };
        if !heap.is_published(receiver) {
            return None;
        }
        let class = heap.instance_class(receiver)?;
        let layout = space.classes.cache(caller).parameter_layouts.get(index)?;
        let matches = |(op, id, target)| (kind == op && id == class).then_some(target);
        layout
            .last_call
            .and_then(matches)
            .or_else(|| layout.previous_call.and_then(matches))
            .or_else(|| {
                space
                    .classes
                    .cache(caller)
                    .dispatch
                    .get(&(index, kind, class))
                    .copied()
            })
    }
}

// 每个编译位置的目标类型固定。只记住普通实例的实际类，不保存对象 ID 或堆地址。
// 不同线程共享机器码，版本、类号和判断结果必须作为一个整体发布。
pub(super) struct TypeCheck {
    pub text: Box<str>,
    pub loader: Loader,
    pub last: std::sync::atomic::AtomicU64,
}

impl TypeCheck {
    pub fn new(text: impl Into<Box<str>>, loader: Loader) -> Self {
        Self {
            text: text.into(),
            loader,
            last: 0.into(),
        }
    }

    #[inline(always)]
    pub fn descriptor(&self, id: u32, heap: &Heap, space: &Metaspace) -> Option<bool> {
        let target = opcode_instanceof::reference_type(&self.text)?;
        self.matches_target(id, target, heap, space)
    }

    #[inline]
    fn matches(&self, id: u32, heap: &Heap, space: &Metaspace) -> Option<bool> {
        self.matches_target(id, &self.text, heap, space)
    }

    #[inline(always)]
    fn matches_target(
        &self,
        id: u32,
        target: &str,
        heap: &Heap,
        space: &Metaspace,
    ) -> Option<bool> {
        use std::sync::atomic::Ordering::{Acquire, Relaxed};
        if target == "java/lang/Object" {
            return Some(true);
        }
        if self.loader.namespace() == 0 {
            if let Some(class) = heap.instance_class(id) {
                // 类号占 20 位。显式定义类可能改变只从 JAR 查询到的继承关系。
                let version = space.definitions.load(Acquire) as u64;
                let key = (version << 32) | ((u64::from(class) + 1) << 1);
                let last = self.last.load(Relaxed);
                if last & !1 == key {
                    return Some(last & 1 != 0);
                }
                let result =
                    opcode_instanceof::matches_class(class as usize, target, space).ok()?;
                // 用户加载器的委派结果可能在没有新定义时改变。
                if space.classes[class as usize].loader.namespace() == 0 {
                    self.last.store(key | u64::from(result), Relaxed);
                }
                return Some(result);
            }
        }
        opcode_instanceof::matches_in(id, target, self.loader, heap, space).ok()
    }
}

pub(super) enum Operation {
    Call(CallTarget, Box<[Kind]>, Option<Kind>),
    Object(usize),
    Lambda(usize),
    Concat(super::concat::Plan),
    Append(super::concat::Plan),
    Reuse(super::concat::Plan, usize, u32, u32),
    StringConcat(usize, u32),
    BasicArray(u8),
    ReferenceArray {
        class: u32,
        rank: u8,
        atype: u8,
    },
    MultiArray {
        class: u32,
        rank: u8,
        atype: u8,
        dims: u8,
    },
    ArrayComponent,
    ReflectArray,
    ArrayStore,
    Subclass(usize),
    EmptyConstructor(usize),
    Monitor {
        enter: bool,
    },
    ReadReference,
    ReadInteger {
        kind: Kind,
        field: Option<Box<std::sync::atomic::AtomicU64>>,
    },
    ReadReferent(u32),
    StoreReference(u32),
    AtomicWrite {
        name: Box<str>,
        kind: Kind,
        cas: bool,
        field: Option<Box<std::sync::atomic::AtomicU64>>,
    },
    TypeQuery {
        instance: bool,
    },
    Descriptor(TypeCheck),
    ArrayDescriptor(u8, u8, Option<Box<str>>),
    Cast(TypeCheck),
    InstanceOf(TypeCheck),
    Static(StaticField),
    WriteStatic(
        StaticField,
        Kind,
        String,
        crate::classloader::loader::Loader,
    ),
}

// 首次创建 Class 镜像可能触发类初始化，机器码只复用已有的镜像。
pub(super) fn cached_class(heap: &Heap, space: &Metaspace, id: u32) -> Option<u32> {
    if id == 0 {
        return None;
    }
    if let Some(class) = heap.instance_class(id) {
        let class = &space.classes[class as usize];
        return heap.class_mirror(class.loader, &class.class_name);
    }
    let name = opcode_instanceof::reference_name(id, heap, space).ok()?;
    heap.class_mirror(opcode_instanceof::reference_loader(id, heap, space), &name)
}

// Field::resolve 已确认字段存在且类已初始化。已加载类的字段表不会删除条目。
pub(super) extern "C" fn read_static(op: &Operation) -> u64 {
    let Operation::Static(field) = op else {
        unreachable!()
    };
    pack(*field.lock().unwrap())
}

pub(super) extern "C" fn allocate(heap: &mut Heap, runtime: &Runtime<'_>, class: usize) -> u64 {
    u64::from(heap.jit_instance(runtime.space, class).unwrap_or(0))
}

pub(super) extern "C" fn register_new(heap: &Heap, first: u32, stride: u32, count: u32) {
    heap.register_new(first, stride, count);
}

// 边界和类型由调用点验证。一次传入整批对象，逐个保护覆盖前后的引用。
pub(super) extern "C" fn store_refs(
    heap: &Heap,
    array: u32,
    index: u32,
    first: u32,
    stride: u32,
    count: u32,
) {
    heap.store_refs(array, index, first, stride, count);
}

// 新对象登记时已标为存活，标记器不会再扫描它的初始引用。发布前补上这些边。
pub(super) extern "C" fn store_link(heap: &Heap, address: usize, value: u32, key: u32, item: u32) {
    if let Some(gc) = heap.concurrent() {
        gc.marker.protect(key);
        gc.marker.protect(item);
    }
    heap.jit_store_reference(address, value);
}

pub(super) extern "C" fn contiguous(heap: &Heap, id: u32) -> i32 {
    i32::from(heap.contiguous(id))
}

// 直接接收机器码的五个参数。失败时尚未写入，由解释器抛异常或执行引用数组的部分复制。
pub(super) extern "C" fn array_copy(
    heap: &Heap,
    src: u32,
    from: i32,
    dst: u32,
    to: i32,
    len: i32,
) -> i32 {
    if len as u32 > 65536 || src == 0 || dst == 0 {
        return 0;
    }
    if heap.try_copy_primitive(src, from as u32, dst, to as u32, len as u32) {
        return 1;
    }
    if !matches!(
        crate::native::native_system::check_array_copy(heap, src, from, dst, to, len),
        Ok(true)
    ) {
        return 0;
    }
    heap.copy_array(src, from as usize, dst, to as usize, len as usize);
    1
}

pub(super) unsafe extern "C" fn access(
    heap: *mut Heap,
    runtime: *mut Runtime<'_>,
    op: &Operation,
    id: u32,
    out: *mut u64,
) -> i32 {
    // SAFETY: 运行线程尚未交出栈，GC 不能移动对象。表和临时槽归该线程独占。
    let (heap, runtime) = unsafe { (&mut *heap, &mut *runtime) };
    // SAFETY: out 是本次 JIT 入口持有的完整参数区，最后一槽保存循环预算。
    let slots = unsafe { &mut *out.cast::<[u64; SLOTS + 1]>() };
    if let Operation::Call(target, input, result) = op {
        let Some(target) = target.resolve(runtime.space, heap, slots[0] as u32) else {
            runtime.missed = Some("dispatch");
            return 0;
        };
        return i32::from(runtime.call(heap, slots, target, input, *result).is_some());
    }
    let Some(result) = op.apply(
        heap,
        runtime.space,
        id,
        &slots[..SLOTS],
        runtime.thread_object,
    ) else {
        return 0;
    };
    slots[0] = result;
    1
}

#[cfg(test)]
mod tests;
