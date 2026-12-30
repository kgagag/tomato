use super::access;
use crate::{
    classfile::class::{Class, ConstantPoolInfo, FieldAccessFlag, InstanceField},
    classloader::loader,
    common::{
        error::{ClassChangeType, Exception, JvmError, Throwable},
        param::DataType,
        stack_frame::StackFrame,
        value::{self, StackFrameValue},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};
use std::sync::atomic::Ordering;

// 四条字段指令都按 Fieldref 里的类名、字段名和描述符解析。
fn field_ref<'a>(
    frame: &StackFrame,
    class: &'a Class,
) -> Result<(&'a String, &'a String, &'a String), Throwable> {
    let Some(&[_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated field instruction"));
    };
    let index = u16::from_be_bytes([hi, lo]);
    let pool = &class.constant_pool;
    let Some(ConstantPoolInfo::Fieldref(owner, signature)) = pool.get(index as usize) else {
        return Err(frame.verify_error("Invalid field reference"));
    };
    let owner = class
        .class_name_at(*owner)
        .ok_or_else(|| frame.verify_error("Invalid field owner"))?;
    let Some(ConstantPoolInfo::NameAndType(name, descriptor)) = pool.get(*signature as usize)
    else {
        return Err(frame.verify_error("Invalid field NameAndType"));
    };
    let (Some(ConstantPoolInfo::Utf8(name)), Some(ConstantPoolInfo::Utf8(descriptor))) =
        (pool.get(*name as usize), pool.get(*descriptor as usize))
    else {
        return Err(frame.verify_error("Invalid field signature"));
    };
    Ok((owner, name, descriptor))
}

// 四条字段指令共用解析顺序。返回符号引用的类、实际声明字段的类和字段名。
pub(super) fn lookup_field(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(usize, usize, String), Throwable> {
    let frame = vm_stack.last().unwrap();
    let (owner, name, descriptor) = field_ref(frame, &metaspace.classes[frame.class])?;
    let (owner, name, descriptor) = (owner.clone(), name.clone(), descriptor.clone());

    // JVMS 5.4.3.2 依次查当前类、直接父接口（递归）、父类。查找时不执行静态初始化。
    let caller = frame.class;
    let owner_id = loader::resolve(
        metaspace.classes[caller].loader,
        &owner,
        vm_stack,
        heap,
        metaspace,
    )?;
    access::check_class(&metaspace.classes[caller], &metaspace.classes[owner_id])?;
    let mut pending = vec![owner_id];
    let mut visited = std::collections::HashSet::new();
    while let Some(id) = pending.pop() {
        let class = &metaspace.classes[id];
        if class
            .field_info
            .get(&name)
            .is_some_and(|f| f.descriptor == descriptor)
        {
            metaspace.constrain(caller, id, &descriptor)?;
            return Ok((owner_id, id, name));
        }
        if !visited.insert(id) {
            continue;
        }
        if !class.super_class_name.is_empty() && !class.is_interface() {
            pending.push(class.super_class_id);
        }
        pending.extend(
            loader::interfaces(id, vm_stack, heap, metaspace)?
                .into_iter()
                .rev(),
        );
    }
    Err(JvmError::NoSuchFieldError {
        class_name: owner,
        field_name: name,
        field_descriptor: Some(descriptor),
        message: "NoSuchFieldError".into(),
    }
    .into())
}

pub(super) fn check_field_kind(
    owner: &str,
    name: &str,
    flags: u16,
    is_static: bool,
) -> Result<(), Throwable> {
    if FieldAccessFlag::Static.is_set(flags) != is_static {
        return Err(JvmError::IncompatibleClassChangeError {
            class_name: owner.to_owned(),
            change_type: ClassChangeType::StaticNonStaticChanged,
            message: name.to_owned(),
        }
        .into());
    }
    Ok(())
}

pub(super) fn check_write(
    frame: &StackFrame,
    space: &Metaspace,
    declaring: usize,
    name: &str,
    flags: u16,
) -> Result<(), Throwable> {
    if !FieldAccessFlag::Final.is_set(flags) {
        return Ok(());
    }
    // OpenJDK 对 Java 8 及更早的 class 文件只限制写入者，53 起还限制初始化方法。
    let init = if FieldAccessFlag::Static.is_set(flags) {
        "<clinit>"
    } else {
        "<init>"
    };
    if frame.class != declaring
        || (space.classes[frame.class].major_version >= 53 && frame.method_name != init)
    {
        return Err(access::denied(
            &space.classes[declaring].class_name,
            name,
            "final field",
            &frame.class_name,
        ));
    }
    Ok(())
}

// 字段描述符指定存储宽度。窄整数在操作数栈上仍然使用 int 的计算规则。
pub(super) fn field_value(
    frame: &StackFrame,
    descriptor: &str,
    value: StackFrameValue,
    heap: &Heap,
    space: &Metaspace,
) -> Result<StackFrameValue, Throwable> {
    use StackFrameValue::*;
    let invalid = || frame.verify_error("Value does not match field descriptor");
    match (descriptor.as_bytes(), value) {
        (b"J", Long(_)) | (b"F", Float(_)) | (b"D", Double(_)) => Ok(value),
        ([b'L' | b'[', ..], Null) => Ok(Null),
        ([b'L' | b'[', ..], Reference(id)) => {
            if !super::opcode_instanceof::descriptor_in(
                id,
                descriptor,
                space.classes[frame.class].loader,
                heap,
                space,
            )? {
                return Err(invalid());
            }
            Ok(value)
        }
        ([ty], v) => v.narrow_int(*ty).ok_or_else(invalid),
        _ => Err(invalid()),
    }
}

fn resolve_instance_field(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<usize, Throwable> {
    let frame = stack.last().unwrap();
    let caller = frame.class;
    let Some(&[_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated field instruction"));
    };
    let index = u16::from_be_bytes([hi, lo]) as usize;
    if space
        .classes
        .cache(caller)
        .instance_fields
        .get(index)
        .is_some()
    {
        return Ok(index);
    }

    let (owner_id, declaring, name) = lookup_field(stack, heap, space)?;
    let field = &space.classes[declaring].field_info[&name];
    let resolved = InstanceField {
        owner_id,
        declaring,
        field_name: name,
        descriptor: field.descriptor.clone(),
        access_flag: field.access_flag,
        data_type: field.data_type.clone(),
        offset: field.offset,
    };
    space
        .classes
        .cache_mut(caller)
        .instance_fields
        .insert(index, resolved);
    Ok(index)
}

// 同一个 Fieldref 会用于不同对象和读写指令，每次都要检查接收者和写权限。
fn instance_field<'a>(
    frame: &StackFrame,
    heap: &Heap,
    metaspace: &'a Metaspace,
    receiver: StackFrameValue,
    index: usize,
    write: bool,
) -> Result<(u32, &'a InstanceField), Throwable> {
    let field = metaspace
        .classes
        .cache(frame.class)
        .instance_fields
        .get(index)
        .expect("resolve_instance_field has populated this entry");
    let owner = &metaspace.classes[field.owner_id].class_name;
    let name = &field.field_name;
    let flags = field.access_flag;
    let declaring = field.declaring;
    let actual = match receiver {
        StackFrameValue::Reference(id) => Some(
            heap.instance_class(id)
                .ok_or_else(|| frame.verify_error("Expected object field receiver"))?
                as usize,
        ),
        StackFrameValue::Null => None,
        _ => return Err(frame.verify_error("Expected object field receiver")),
    };
    access::check_member(frame, metaspace, declaring, name, flags, "field", actual)?;
    check_field_kind(owner, name, flags, false)?;
    if write {
        check_write(frame, metaspace, declaring, name, flags)?;
    }
    let (StackFrameValue::Reference(id), Some(actual)) = (receiver, actual) else {
        return Err(Exception::null_pointer("Null field receiver").into());
    };
    if !metaspace.extends(actual, field.owner_id) {
        return Err(frame.verify_error("Wrong field receiver class"));
    }
    Ok((id, field))
}

// 对普通数值也保留读写间的依赖，避免两个线程互相转发读到的值时形成因果环。
// 以实际声明字段的标志为准。返回值依次是读取和写入使用的内存序。
#[inline]
fn numeric_order(flags: u16) -> (Ordering, Ordering) {
    if FieldAccessFlag::Volatile.is_set(flags) || FieldAccessFlag::Final.is_set(flags) {
        (Ordering::SeqCst, Ordering::SeqCst)
    } else {
        (Ordering::Acquire, Ordering::Release)
    }
}

#[test]
fn instance_field_order_follows_declaration() {
    let public = FieldAccessFlag::Public as u16;
    assert_eq!(
        numeric_order(public),
        (Ordering::Acquire, Ordering::Release)
    );
    for flag in [FieldAccessFlag::Volatile, FieldAccessFlag::Final] {
        assert_eq!(
            numeric_order(public | flag as u16),
            (Ordering::SeqCst, Ordering::SeqCst)
        );
    }
}

#[inline]
pub fn putfield(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    // 解析期间可能回调 Java 并触发 GC，接收者和值先留在栈上。
    let resolved = resolve_instance_field(vm_stack, heap, metaspace)?;
    let frame = vm_stack.last_mut().unwrap();
    let &[receiver, value] = frame.operands()?;
    let (id, field) = instance_field(frame, heap, metaspace, receiver, resolved, true)?;
    // 已匹配声明类型的数值直接写入，窄整数转换、引用检查及错误值走通用路径。
    let (_, order) = numeric_order(field.access_flag);
    let offset = field.offset;
    match (&field.data_type, value) {
        (DataType::Int, StackFrameValue::Int(v)) => heap.store_field32(id, offset, v as u32, order),
        (DataType::Long, StackFrameValue::Long(v)) => {
            heap.store_field64(id, offset, v as u64, order)
        }
        (DataType::Float, StackFrameValue::Float(v)) => {
            heap.store_field32(id, offset, v.to_bits(), order)
        }
        (DataType::Double, StackFrameValue::Double(v)) => {
            heap.store_field64(id, offset, v.to_bits(), order)
        }
        _ => {
            let value = field_value(frame, &field.descriptor, value, heap, metaspace)?;
            write_value(heap, id, offset, &field.data_type, value)?;
        }
    }
    frame.op_stack.truncate(frame.op_stack.len() - 2);
    frame.pc += 3;
    Ok(())
}

pub(crate) fn is_thread_status(declaring: &str, name: &str) -> bool {
    name == "threadStatus" && declaring == "java/lang/Thread"
}

pub fn getfield(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let resolved = resolve_instance_field(vm_stack, heap, metaspace)?;
    let frame = vm_stack.last_mut().unwrap();
    let &[receiver] = frame.operands()?;
    let (id, field) = instance_field(frame, heap, metaspace, receiver, resolved, false)?;
    // 读取时以线程表中的实时状态为准。
    let value = if is_thread_status(
        &metaspace.classes[field.declaring].class_name,
        &field.field_name,
    ) {
        let state = metaspace.threads.state(id);
        StackFrameValue::Int(if state == 0 {
            heap.get_field_i32(id, field.offset)
        } else {
            state
        })
    } else {
        let (order, _) = numeric_order(field.access_flag);
        let offset = field.offset;
        match field.data_type {
            DataType::Int => StackFrameValue::Int(heap.load_field32(id, offset, order) as i32),
            DataType::Long => StackFrameValue::Long(heap.load_field64(id, offset, order) as i64),
            DataType::Float => {
                StackFrameValue::Float(f32::from_bits(heap.load_field32(id, offset, order)))
            }
            DataType::Double => {
                StackFrameValue::Double(f64::from_bits(heap.load_field64(id, offset, order)))
            }
            _ => read_value(heap, id, offset, &field.data_type),
        }
    };
    frame.replace_top(value);
    frame.pc += 3;
    Ok(())
}

// 反射与普通字节码共用字段宽度和引用编码。
pub(crate) fn read_value(heap: &Heap, id: u32, offset: u32, ty: &DataType) -> StackFrameValue {
    match ty {
        DataType::Int => StackFrameValue::Int(heap.get_field_i32(id, offset)),
        DataType::Long => StackFrameValue::Long(heap.get_field_i64(id, offset)),
        DataType::Float => StackFrameValue::Float(heap.get_field_f32(id, offset)),
        DataType::Double => StackFrameValue::Double(heap.get_field_f64(id, offset)),
        DataType::Short => StackFrameValue::Short(heap.get_field_i16(id, offset)),
        DataType::Byte => StackFrameValue::Byte(heap.get_field_i8(id, offset)),
        DataType::Boolean => StackFrameValue::Boolean(heap.get_field_i8(id, offset) == 1),
        DataType::Char => StackFrameValue::Int(heap.get_field_i16(id, offset) as u16 as i32),
        DataType::Reference(_) | DataType::Array { .. } => heap
            .get_field_ptr(id, offset)
            .map_or(StackFrameValue::Null, StackFrameValue::Reference),
        DataType::Unknown => unreachable!(),
    }
}

pub(crate) fn write_value(
    heap: &mut Heap,
    id: u32,
    offset: u32,
    ty: &DataType,
    value: StackFrameValue,
) -> Result<(), Throwable> {
    match ty {
        DataType::Int => heap.put_field_i32(id, offset, value::as_i32(&value)?),
        DataType::Long => heap.put_field_i64(id, offset, value::as_i64(&value)?),
        DataType::Float => heap.put_field_f32(id, offset, value::as_f32(&value)?),
        DataType::Double => heap.put_field_f64(id, offset, value::as_f64(&value)?),
        DataType::Byte | DataType::Boolean => heap.put_field_i8(id, offset, value::as_i8(&value)?),
        DataType::Char => heap.put_field_i16(id, offset, value::as_i32(&value)? as i16),
        DataType::Short => heap.put_field_i16(id, offset, value::as_i16(&value)?),
        DataType::Reference(_) | DataType::Array { .. } => {
            heap.put_field_u32(id, offset, value::as_u32(&value)?)
        }
        DataType::Unknown => unreachable!(),
    }
    Ok(())
}
