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

pub(super) enum Field {
    Static {
        field: StaticField,
        immutable: bool,
    },
    WriteStatic(StaticField, String, crate::classloader::loader::Loader),
    Instance {
        owner: usize,
        instance_size: u32,
        offset: u32,
        ty: DataType,
        reference_write: Option<String>,
        referent: bool,
        final_ref: bool,
    },
}

impl Kind {
    pub fn descriptor(ty: &str) -> Option<Self> {
        Some(match ty.as_bytes().first()? {
            b'B' | b'C' | b'S' | b'Z' | b'I' => Self::Int,
            b'J' => Self::Long,
            b'D' => Self::Double,
            b'F' => Self::Float,
            b'L' | b'[' => Self::Ref,
            _ => return None,
        })
    }
}

impl Field {
    pub fn resolve(
        classes: &crate::runtime::classes::Classes,
        caller: &Class,
        index: u16,
        op: u8,
        constructor: bool,
        waiting: &mut Vec<Dependency>,
    ) -> Option<(Self, Kind, bool)> {
        let Cp::Fieldref(owner, sig) = caller.constant_pool.get(index as usize)? else {
            return None;
        };
        if matches!(op, 0xb2 | 0xb3) {
            let Some(field) = classes.cache(caller.id).static_fields.get(index as usize) else {
                waiting.push(Dependency::StaticField(caller.id, index));
                return None;
            };
            let owner = classes.get(field.declaring)?;
            if !owner.init.initialized() {
                waiting.push(Dependency::Initialization(field.declaring));
                return None;
            }
            let k = Kind::descriptor(&field.descriptor)?;
            let volatile = Flag::Volatile.is_set(field.access_flag);
            if op == 0xb3 {
                if Flag::Final.is_set(field.access_flag) {
                    return None;
                }
                // WriteStatic 和解释器共用字段锁和 store_static 的引用屏障。
                return Some((
                    Self::WriteStatic(field.value.clone(), field.descriptor.clone(), owner.loader),
                    k,
                    volatile,
                ));
            }
            let immutable = Flag::Final.is_set(field.access_flag) && !volatile;
            return Some((
                Self::Static {
                    field: field.value.clone(),
                    immutable,
                },
                k,
                volatile,
            ));
        }
        let Cp::NameAndType(name, desc) = caller.constant_pool.get(*sig as usize)? else {
            return None;
        };
        let Cp::Utf8(name) = caller.constant_pool.get(*name as usize)? else {
            return None;
        };
        let Cp::Utf8(desc) = caller.constant_pool.get(*desc as usize)? else {
            return None;
        };
        let owner = caller.class_name_at(*owner)?;
        // 尚未走过的分支也可以读取已加载类直接声明的字段。继承字段仍依赖解释器的解析结果。
        let (owner_id, declaring) = if owner == &caller.class_name
            && caller.field_info.contains_key(name)
        {
            (caller.id, caller)
        } else if let Some(resolved) = classes.cache(caller.id).instance_fields.get(index as usize)
        {
            let declaring = &classes[resolved.declaring];
            (resolved.owner_id, declaring)
        } else {
            if caller.loader.namespace() != 0 {
                waiting.push(Dependency::InstanceField(caller.id, index));
                return None;
            }
            let Some(class) = classes
                .iter()
                .find(|c| c.loader.namespace() == 0 && c.class_name == *owner)
                .filter(|c| c.field_info.contains_key(name))
            else {
                waiting.push(Dependency::InstanceField(caller.id, index));
                return None;
            };
            crate::interpreter::instructions::access::check_class(caller, class).ok()?;
            (class.id, class)
        };
        let field = declaring.field_info.get(name)?;
        if declaring.id != caller.id && !Flag::Public.is_set(field.access_flag) {
            use crate::interpreter::instructions::access::same_package;
            if Flag::Private.is_set(field.access_flag) {
                return None;
            }
            if !same_package(declaring, caller) {
                // 跨包 protected 要求接收者是调用类或其子类。只有符号引用
                // 指向调用类本身时，field_address 对 owner 的检查才能直接证明这一点。
                if !Flag::Protected.is_set(field.access_flag) || owner_id != caller.id {
                    return None;
                }
                std::iter::successors(Some(caller), |c| {
                    if c.super_class_name.is_empty() {
                        None
                    } else {
                        classes.get(c.super_class_id)
                    }
                })
                .find(|c| c.id == declaring.id)?;
            }
        }
        // 实例字段读写均使用原子指令，窄字段写入用 CAS 保留相邻字节。
        let write = op == 0xb5;
        let flags = field.access_flag;
        let kind = Kind::descriptor(desc)?;
        let own_init =
            constructor && owner == &caller.class_name && caller.field_info.contains_key(name);
        if &field.descriptor != desc
            || Flag::Static.is_set(flags)
            // 等待和阻塞状态由线程表维护，不能只读堆里的字段。
            || opcode_field::is_thread_status(&declaring.class_name, name)
            || write && Flag::Final.is_set(flags) && !own_init
        {
            return None;
        }
        Some((
            Self::Instance {
                owner: owner_id,
                instance_size: classes.get(owner_id)?.instance_size,
                offset: field.offset,
                ty: field.data_type.clone(),
                referent: declaring.declared_referent() == Some(field.offset),
                reference_write: (write && kind == Kind::Ref).then(|| desc.clone()),
                final_ref: kind == Kind::Ref && Flag::Final.is_set(flags),
            },
            kind,
            Flag::Volatile.is_set(flags),
        ))
    }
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

impl Operation {
    fn apply(
        &self,
        heap: &mut Heap,
        space: &Metaspace,
        id: u32,
        slots: &[u64],
        thread: u32,
    ) -> Option<u64> {
        match self {
            Self::Call(..) => unreachable!("handled by Runtime::call"),
            Self::StringConcat(class, value) => {
                let result = super::concat::join(heap, space, *class, *value, id, slots[0] as u32);
                Some(u64::from(result.unwrap_or(0)))
            }
            Self::Reuse(plan, class, value, count) => {
                if id == 0
                    || heap.instance_class(id)? as usize != *class
                    || heap.get_field_i32(id, *count) != 0
                {
                    return None;
                }
                let buf = heap.raw_reference(id, *value)?;
                let capacity = heap.char_array(buf)?.len;
                let result = plan.build(heap, space, slots)?;
                let src = heap.raw_reference(result, plan.value)?;
                let n = heap.char_array(src)?.len;
                if n > capacity {
                    return None;
                }
                heap.copy_array(src, 0, buf, 0, n);
                heap.put_field_i32(id, *count, n as i32);
                Some(u64::from(result))
            }
            Self::Append(plan) => plan.append(heap, space, id, slots).map(u64::from),
            Self::Concat(plan) => plan.build(heap, space, slots).map(u64::from),
            Self::Lambda(id) => {
                let object = heap.jit_alloc(space).object(*id).ok()? as u32;
                for (field, &bits) in space.classes[*id].field_info.values().zip(slots) {
                    let value = Kind::descriptor(&field.descriptor)?.unpack(bits);
                    opcode_field::write_value(heap, object, field.offset, &field.data_type, value)
                        .ok()?;
                }
                Some(object as u64)
            }
            Self::Object(class) => Some(heap.jit_alloc(space).object(*class).ok()? as u64),
            Self::BasicArray(atype) => {
                let len = u32::try_from(id as i32).ok()?;
                Some(heap.jit_alloc(space).basic_array(*atype, len, 1).ok()? as u64)
            }
            Self::ReferenceArray { class, rank, atype } => {
                let len = u32::try_from(id as i32).ok()?;
                Some(
                    heap.jit_alloc(space)
                        .reference_array(*class, len, *rank, *atype)
                        .ok()? as u64,
                )
            }
            Self::MultiArray {
                class,
                rank,
                atype,
                dims,
            } => {
                // 先检查所有长度（即使外层长度为零），再分配。限制单次辅助调用的工作量。
                let mut lengths = [0; u8::MAX as usize];
                let lengths = &mut lengths[..*dims as usize];
                let mut count = 1u64;
                let mut remaining = 65536u64;
                for (len, &value) in lengths.iter_mut().zip(slots) {
                    *len = u32::try_from(value as i32).ok()?;
                    count = count.checked_mul(u64::from(*len))?;
                    remaining = remaining.checked_sub(count)?;
                }
                let root = crate::interpreter::instructions::opcode_array::build_dimensions(
                    heap,
                    *rank,
                    lengths,
                    |heap, len, depth| {
                        let mut alloc = heap.jit_alloc(space);
                        if depth == 1 && *atype != 12 {
                            alloc.basic_array(*atype, len, depth)
                        } else {
                            alloc.reference_array(*class, len, depth, *atype)
                        }
                    },
                )
                .ok()?;
                Some(root as u64)
            }
            Self::ArrayComponent => {
                crate::native::native_array::cached_component(heap, id).map(u64::from)
            }
            Self::ReflectArray => {
                crate::native::native_array::try_new_array(heap, space, id, slots[0] as i32)
                    .map(u64::from)
            }
            Self::ArrayStore => {
                let value = slots[0] as u32;
                if value != 0 {
                    opcode_instanceof::check_store(id, value, heap, space).ok()?;
                }
                Some(0)
            }
            Self::TypeQuery { instance } => {
                crate::native::native_class::type_query(id, slots[0] as u32, *instance, heap, space)
                    .ok()
                    .map(u64::from)
            }
            Self::ReadReferent(offset) => Some(heap.get_field_ptr(id, *offset).unwrap_or(0).into()),
            Self::StoreReference(offset) => {
                heap.put_field_reference(id, *offset, slots[0] as u32);
                Some(0)
            }
            Self::ReadReference => {
                crate::native::native_unsafe::read_array_reference(heap, id, slots[0])
            }
            Self::ReadInteger { kind, field } => {
                if id == 0 || slots[0] > i32::MAX as u64 {
                    return None;
                }
                let offset = slots[0] as u32;
                let class = heap.instance_class(id)?;
                let info =
                    crate::native::native_unsafe::field_at_offset(space, class as usize, offset)
                        .ok()?;
                let value = match (kind, &info.data_type) {
                    (Kind::Int, DataType::Int) => heap.get_field_i32(id, offset) as u32 as u64,
                    (Kind::Long, DataType::Long) => heap.get_field_i64(id, offset) as u64,
                    _ => return None,
                };
                if let Some(cache) = field {
                    let tag = class << crate::runtime::heap::CLASS_SHIFT;
                    let key = (u64::from(tag) << 32) | u64::from(offset);
                    cache.store(key, std::sync::atomic::Ordering::Release);
                }
                Some(value)
            }
            Self::AtomicWrite {
                name,
                kind,
                cas,
                field,
            } => {
                let offset = slots[0];
                let expected = cas.then(|| kind.unpack(slots[1]));
                let new = kind.unpack(slots[if *cas { 2 } else { 1 }]);
                let result = crate::native::native_unsafe::atomic_write(
                    heap, space, id, offset, name, expected, new,
                )
                .ok()?;
                // 同一个调用点的操作和类型固定。只缓存经过完整校验的实例布局，
                // final 字段继续走带冻结屏障的路径。缓存中不含对象引用或地址。
                if let Some(cache) = field {
                    if let Some(class) = heap.instance_class(id) {
                        // atomic_write 已经验证过该实例偏移能放进 u32。
                        let offset = offset as u32;
                        if crate::native::native_unsafe::field_at_offset(
                            space,
                            class as usize,
                            offset,
                        )
                        .is_ok_and(|f| !Flag::Final.is_set(f.access_flag))
                        {
                            let tag = class << crate::runtime::heap::CLASS_SHIFT;
                            let key = (u64::from(tag) << 32) | u64::from(offset);
                            cache.store(key, std::sync::atomic::Ordering::Release);
                        }
                    }
                }
                // CAS 未命中也是正常执行，不能让解释器重试。
                Some(u64::from(result.unwrap_or(false)))
            }
            Self::Monitor { enter } => {
                if id == 0 || thread == 0 {
                    return None;
                }
                // 无竞争和同线程重入复用解释器的锁表。等待前必须回退，才能交出 GC 根。
                if *enter {
                    space.threads.try_enter(thread, id).then_some(0)
                } else {
                    space.threads.exit(thread, id).ok().map(|_| 0)
                }
            }
            Self::EmptyConstructor(owner) => {
                if id == 0 || !heap.is_published(id) {
                    return None;
                }
                let class = heap.instance_class(id)? as usize;
                (!space.classes.get(class)?.has_finalizer && space.extends(class, *owner))
                    .then_some(0)
            }
            Self::Subclass(owner) => {
                space.classes.get(id as usize)?;
                space.extends(id as usize, *owner).then_some(0)
            }
            Self::Descriptor(check) => (id == 0 || check.descriptor(id, heap, space)?).then_some(0),
            Self::Cast(check) => (id == 0 || check.matches(id, heap, space)?).then_some(id as u64),
            Self::ArrayDescriptor(rank, atype, base) => {
                let target = (*rank, *atype, base.as_deref());
                (id == 0
                    || heap.is_array(id as usize)
                        && opcode_instanceof::matches_array(id, target, heap, space).ok()?)
                .then_some(id as u64)
            }
            Self::InstanceOf(check) => Some(u64::from(id != 0 && check.matches(id, heap, space)?)),
            Self::WriteStatic(field, k, desc, loader) => {
                let mut v = k.unpack(slots[0]);
                if *k == Kind::Int {
                    v = v.narrow_int(desc.as_bytes()[0])?;
                }
                if *k == Kind::Ref
                    && slots[0] != 0
                    && !opcode_instanceof::descriptor_in(
                        slots[0] as u32,
                        desc,
                        *loader,
                        heap,
                        space,
                    )
                    .ok()?
                {
                    return None;
                }
                heap.store_static(&mut *field.lock().ok()?, v);
                Some(0)
            }
            Self::Static(..) => unreachable!("handled by read_static"),
        }
    }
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
mod tests {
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
}
