//! 机器码复用解释器的堆布局和类型检查。这里只保存类编号、描述符和字段偏移。
use super::{
    calls::Pending,
    slots::{pack, Kind, SLOTS},
    Cached, MethodIndex, State,
};
use crate::{
    classfile::class::{Class, ConstantPoolInfo as Cp, FieldAccessFlag as Flag, InitState},
    common::param::DataType,
    interpreter::instructions::opcode_instanceof,
    runtime::{heap::Heap, metaspace::Metaspace},
};

// 机器码只在本次调用内使用这些指针，GC 压缩后会从堆重新取得。
#[repr(C)]
pub(super) struct Runtime<'a> {
    pub memory: *mut u8,
    pub map: *const u32,
    pub count: usize,
    pub used: usize,
    pub recursion_left: u32,
    pub calls_left: u32,
    pub cache: &'a [Cached],
    pub methods: &'a [Vec<State>],
    pub pending: Vec<Pending<'a>>,
    pub links_left: usize,
    pub space: &'a Metaspace,
    pub operations: &'a [Operation],
}

impl<'a> Runtime<'a> {
    pub fn new(heap: &mut Heap, space: &'a Metaspace, operations: &'a [Operation]) -> Self {
        Self {
            memory: heap.jit_memory(),
            map: heap.address_map.as_ptr(),
            count: heap.address_map.len(),
            used: heap.used,
            recursion_left: 0,
            calls_left: 32_768,
            cache: &[],
            methods: &[],
            pending: Vec::new(),
            links_left: 0,
            space,
            operations,
        }
    }
}

pub(super) enum Operation {
    Call(MethodIndex, Box<[Kind]>, Option<Kind>),
    Object(usize),
    BasicArray(u8),
    ReferenceArray { class: u32, rank: u8, atype: u8 },
    ArrayStore,
    Subclass(usize),
    ArrayCopy,
    Descriptor(String),
    Cast(String),
    InstanceOf(String),
    Static(usize, String),
}

pub(super) enum Field {
    Static(usize, String),
    Instance {
        owner: usize,
        instance_size: u32,
        offset: u32,
        ty: DataType,
        reference_write: Option<String>,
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
        classes: &[Class],
        caller: &Class,
        index: u16,
        op: u8,
        constructor: bool,
    ) -> Option<(Self, Kind)> {
        if op == 0xb2 {
            let (id, name) = caller.static_fields.get(&index)?;
            let owner = classes.get(*id)?;
            let field = owner.field_info.get(name.as_ref())?;
            if owner.init_state != InitState::Initialized
                || Flag::Volatile.is_set(field.access_flag)
            {
                return None;
            }
            return Some((
                Self::Static(*id, name.to_string()),
                Kind::descriptor(&field.descriptor)?,
            ));
        }
        let Cp::Fieldref(owner, sig) = caller.constant_pool.get(index as usize)? else {
            return None;
        };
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
        let (owner_id, declaring) =
            if owner == &caller.class_name && caller.field_info.contains_key(name) {
                (caller.id, caller)
            } else if let Some(Some(resolved)) = caller.instance_fields.get(index as usize) {
                let declaring = classes
                    .iter()
                    .find(|c| c.class_name == resolved.declaring)?;
                (resolved.owner_id, declaring)
            } else {
                let class = classes.iter().find(|c| c.class_name == *owner)?;
                crate::interpreter::instructions::access::check_class(&caller.class_name, class)
                    .ok()?;
                (class.id, class)
            };
        let field = declaring.field_info.get(name)?;
        // 跨包 protected 还要检查实际接收者，保留给解释器处理。
        if declaring.id != caller.id
            && !Flag::Public.is_set(field.access_flag)
            && (Flag::Private.is_set(field.access_flag)
                || declaring.class_name.rsplit_once('/').map(|p| p.0)
                    != caller.class_name.rsplit_once('/').map(|p| p.0))
        {
            return None;
        }
        let write = op == 0xb5;
        let flags = field.access_flag;
        let kind = Kind::descriptor(desc)?;
        let own_init =
            constructor && owner == &caller.class_name && caller.field_info.contains_key(name);
        if &field.descriptor != desc
            || Flag::Static.is_set(flags)
            || Flag::Volatile.is_set(flags)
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
                reference_write: (write && kind == Kind::Ref).then(|| desc.clone()),
            },
            kind,
        ))
    }
}

impl Operation {
    fn apply(&self, heap: &mut Heap, space: &Metaspace, id: u32, slots: &[u64]) -> Option<u64> {
        match self {
            Self::Call(..) => unreachable!("handled by Runtime::call"),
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
            Self::ArrayStore => {
                let value = slots[0] as u32;
                if value != 0 {
                    opcode_instanceof::check_store(id, value, heap, space).ok()?;
                }
                Some(0)
            }
            Self::ArrayCopy => {
                let (src, src_pos) = (slots[0] as u32, slots[1] as i32);
                let (dst, dst_pos, len) = (slots[2] as u32, slots[3] as i32, slots[4] as i32);
                // 引用数组可能只写入部分元素就抛异常，必须在写入前交回解释器。
                if len > 65536
                    || !crate::native::native_system::check_array_copy(
                        heap, src, src_pos, dst, dst_pos, len,
                    )
                    .ok()?
                {
                    return None;
                }
                heap.copy_primitive_array(
                    src,
                    src_pos as usize,
                    dst,
                    dst_pos as usize,
                    len as usize,
                );
                Some(0)
            }
            Self::Subclass(owner) => {
                space.classes.get(id as usize)?;
                space
                    .is_subclass_of(id as usize, &space.classes[*owner].class_name)
                    .then_some(0)
            }
            Self::Descriptor(desc) => (id == 0
                || opcode_instanceof::matches_descriptor(id, desc, heap, space).ok()?)
            .then_some(0),
            Self::Cast(name) => (id == 0
                || opcode_instanceof::matches_reference(id, name, heap, space).ok()?)
            .then_some(id as u64),
            Self::InstanceOf(name) => Some(u64::from(
                id != 0 && opcode_instanceof::matches_reference(id, name, heap, space).ok()?,
            )),
            Self::Static(..) => unreachable!("handled by read_static"),
        }
    }
}

// Field::resolve 已确认字段存在且类已初始化。已加载类的字段表不会删除条目。
pub(super) extern "C" fn read_static(runtime: &Runtime<'_>, index: u32) -> u64 {
    let Operation::Static(class, name) = &runtime.operations[index as usize] else {
        unreachable!()
    };
    pack(runtime.space.classes[*class].field_info[name].value)
}

pub(super) unsafe extern "C" fn access(
    heap: *mut Heap,
    runtime: *mut Runtime<'_>,
    index: u32,
    id: u32,
    out: *mut u64,
) -> i32 {
    // SAFETY: run 持有 Vm 锁，表、堆和临时槽的生命周期覆盖本次调用。
    let (heap, runtime) = unsafe { (&mut *heap, &mut *runtime) };
    // SAFETY: out 是本次 JIT 入口持有的完整参数区，最后一槽保存循环预算。
    let slots = unsafe { &mut *out.cast::<[u64; SLOTS + 1]>() };
    let Some(op) = runtime.operations.get(index as usize) else {
        return 0;
    };
    if let Operation::Call(target, input, result) = op {
        return i32::from(runtime.call(heap, slots, *target, input, *result).is_some());
    }
    let Some(result) = op.apply(heap, runtime.space, id, &slots[..SLOTS]) else {
        return 0;
    };
    // 分配可能使地址表扩容，后续指令必须看见新对象和新表。
    runtime.memory = heap.jit_memory();
    if runtime.used != heap.used {
        runtime.map = heap.address_map.as_ptr();
        runtime.count = heap.address_map.len();
        runtime.used = heap.used;
    }
    slots[0] = result;
    1
}
