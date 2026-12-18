use crate::{
    classfile::class::{Class, ConstantPoolInfo, FieldAccessFlag},
    common::{
        error::{ClassChangeType, Exception, JvmError, Throwable},
        param::DataType,
        stack_frame::StackFrame,
        value::{self, StackFrameValue},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

// 四条字段指令都按 Fieldref 里的类名、字段名和描述符解析。
pub(super) fn field_ref<'a>(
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
            if !super::opcode_instanceof::matches_descriptor(id, descriptor, heap, space)? {
                return Err(invalid());
            }
            Ok(value)
        }
        ([ty], v) => v.narrow_int(*ty).ok_or_else(invalid),
        _ => Err(invalid()),
    }
}

fn instance_field<'a>(
    frame: &mut StackFrame,
    heap: &Heap,
    metaspace: &'a Metaspace,
) -> Result<(u32, u32, DataType, &'a str), Throwable> {
    let (owner, name, descriptor) = field_ref(frame, &metaspace.classes[frame.class])?;
    let id = match frame.pop_operand()? {
        StackFrameValue::Reference(id) => id,
        StackFrameValue::Null => return Err(Exception::null_pointer("Null field receiver").into()),
        _ => return Err(frame.verify_error("Expected field receiver")),
    };
    let (_, offset, ty, flags, _) = metaspace.get_field_tuple(owner, name, descriptor)?;
    check_field_kind(owner, name, flags, false)?;
    // 在按偏移读写内存前确认接收者确实包含该字段。
    if heap.is_array(id as usize) {
        return Err(frame.verify_error("Expected object field receiver"));
    }
    let actual = &metaspace.classes[heap.get_object_class_id(id as usize)? as usize].class_name;
    if actual != owner && !metaspace.is_subclass(actual, owner) {
        return Err(frame.verify_error("Wrong field receiver class"));
    }
    Ok((id, offset, ty, descriptor))
}

pub fn putfield(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let value = frame.pop_operand()?;
    let (id, offset, ty, descriptor) = instance_field(frame, heap, metaspace)?;
    let value = field_value(frame, descriptor, value, heap, metaspace)?;
    write_value(heap, id, offset, &ty, value)?;
    frame.pc += 3;
    Ok(())
}

pub fn getfield(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let (id, offset, ty, _) = instance_field(frame, heap, metaspace)?;
    frame.op_stack.push(read_value(heap, id, offset, &ty));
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
