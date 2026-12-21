//! 机器码复用解释器的堆布局和类型检查。这里只保存类编号、描述符和字段偏移。
use super::slots::{pack, Kind};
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
            space,
            operations,
        }
    }
}

pub(super) enum Operation {
    Subclass(usize),
    Native(crate::native::native::LeafNative, Vec<Kind>),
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
    pub fn resolve(classes: &[Class], caller: &Class, index: u16, op: u8) -> Option<(Self, Kind)> {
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
        // 自己声明的字段可直接确定。跨类字段要求解释器已解析，且不涉及 protected 接收者限制。
        let (owner_id, field) =
            if owner == &caller.class_name && caller.field_info.contains_key(name) {
                (caller.id, caller.field_info.get(name)?)
            } else {
                let resolved = caller.instance_fields.get(index as usize)?.as_ref()?;
                let declaring = classes
                    .iter()
                    .find(|c| c.class_name == resolved.declaring)?;
                let field = declaring.field_info.get(name)?;
                if !Flag::Public.is_set(field.access_flag)
                    && (Flag::Private.is_set(field.access_flag)
                        || declaring.class_name.rsplit_once('/').map(|p| p.0)
                            != caller.class_name.rsplit_once('/').map(|p| p.0))
                {
                    return None;
                }
                (resolved.owner_id, field)
            };
        let write = op == 0xb5;
        let flags = field.access_flag;
        let kind = Kind::descriptor(desc)?;
        if &field.descriptor != desc
            || Flag::Static.is_set(flags)
            || Flag::Volatile.is_set(flags)
            || write && (Flag::Final.is_set(flags) || kind == Kind::Ref)
        {
            return None;
        }
        Some((
            Self::Instance {
                owner: owner_id,
                instance_size: classes.get(owner_id)?.instance_size,
                offset: field.offset,
                ty: field.data_type.clone(),
            },
            kind,
        ))
    }
}

impl Operation {
    fn apply(&self, heap: &mut Heap, space: &Metaspace, id: u32, slots: &[u64]) -> Option<u64> {
        match self {
            Self::Native(call, kinds) => {
                let mut frame = crate::common::stack_frame::StackFrame::new(
                    0,
                    0,
                    0,
                    vec![],
                    String::new(),
                    String::new(),
                    String::new(),
                );
                for (&kind, &bits) in kinds.iter().zip(slots) {
                    let arg = kind.unpack(bits);
                    // 引用数组复制可能先写入前缀再抛异常。只允许原子完成的基本类型数组操作。
                    if kind == Kind::Ref {
                        let id = bits as u32;
                        if id == 0 || !heap.is_array(id as usize) {
                            return None;
                        }
                        let (_, ty, depth) = heap.get_array_info(id);
                        if depth != 1 || ty == 12 || heap.get_array_length(id) > 65536 {
                            return None;
                        }
                    }
                    frame.op_stack.push(arg);
                }
                call(&mut frame, heap, space).ok()?;
                let result = frame.op_stack.pop().map_or(0, pack);
                frame.recycle();
                Some(result)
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
            Self::Static(class, name) => {
                Some(pack(space.classes[*class].field_info.get(name)?.value))
            }
        }
    }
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
    let Some(result) = runtime.operations.get(index as usize).and_then(|op| {
        op.apply(heap, runtime.space, id, unsafe {
            std::slice::from_raw_parts(out, super::SLOTS)
        })
    }) else {
        return 0;
    };
    // arraycopy 等 Native 可能借用并修改堆。重新取指针供后续机器码使用。
    runtime.memory = heap.jit_memory();
    unsafe { out.write(result) };
    1
}
