use super::*;

pub(in crate::jit) enum Field {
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
