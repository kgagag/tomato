use super::*;

impl Operation {
    pub(super) fn apply(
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
                let result =
                    crate::jit::concat::join(heap, space, *class, *value, id, slots[0] as u32);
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
