use log::info;

use crate::{
    classfile::class::{Class, ConstantPoolInfo, FieldInfo},
    common::{
        error::{Exception, JvmError, Throwable},
        param::DataType,
        stack_frame::StackFrame,
        value::{self, number_u64, StackFrameValue},
    },
    runtime::{
        heap::{self, Heap},
        metaspace::{self, Metaspace},
    },
};

// 实例字段和静态字段都必须使用 NameAndType 中的完整字段描述符。
pub(super) fn field_name_and_descriptor(class: &Class, index: u16) -> Result<(&String, &String), Throwable> {
    let pool = &class.constant_pool;
    if let Some(ConstantPoolInfo::NameAndType(name, descriptor)) = pool.get(index as usize) {
        if let (Some(ConstantPoolInfo::Utf8(name)), Some(ConstantPoolInfo::Utf8(descriptor))) =
            (pool.get(*name as usize), pool.get(*descriptor as usize))
        {
            return Ok((name, descriptor));
        }
    }
    Err(JvmError::class_format(&class.class_name, "Invalid field NameAndType", None).into())
}

pub fn putfield(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let frame = &mut vm_stack[frame_index];
    let index: u16 = u16::from_be_bytes([frame.code[frame.pc + 1], frame.code[frame.pc + 2]]);
    let this_class = &metaspace.classes[frame.class];
    let field_ref: &ConstantPoolInfo = &this_class.constant_pool[index as usize];
    let value: StackFrameValue = frame.op_stack.pop().unwrap();
    let stack_frame_value: StackFrameValue = frame.op_stack.pop().unwrap();
    let object_id = {
        match stack_frame_value {
            StackFrameValue::Reference(id) => id,
            StackFrameValue::Null => return Err(Exception::null_pointer("Null pointer exception").into()),
            _ => panic!(),
        }
    };
    match field_ref {
        ConstantPoolInfo::Fieldref(class_index, name_and_type_index) => {
            // 字段解析从 Fieldref 指定的类开始，同名字段不按对象的运行时类型分派。
            let owner = this_class
                .class_name_at(*class_index)
                .ok_or_else(|| JvmError::class_format(&frame.class_name, "Invalid field owner", None))?;
            let (field_name, descriptor) =
                field_name_and_descriptor(this_class, *name_and_type_index)?;
            let (_field_index, offset, data_type, access_flag, class_name) =
                metaspace.get_field_tupple(owner, field_name, descriptor)?;
            if access_flag & 0x0008 == 0 {
                write_value(heap, object_id, offset, &data_type, value)?;
            } else {
                metaspace.put_field_value_to_root(&class_name, &field_name.clone(), value)?;
            }
        }
        _ => panic!(),
    }
    frame.pc += 3;
    Ok(())
}

pub fn getfield(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let frame = &mut vm_stack[frame_index];
    let index: u16 = u16::from_be_bytes([frame.code[frame.pc + 1], frame.code[frame.pc + 2]]);
    let this_class = &metaspace.classes[frame.class];
    let field_ref: &ConstantPoolInfo = &this_class.constant_pool[index as usize];
    let stack_frame_value: StackFrameValue = frame.op_stack.pop().unwrap();
    let object_id = match stack_frame_value {
        StackFrameValue::Reference(id) => id,
        StackFrameValue::Null => {
            return Err(Throwable::Exception(
                crate::common::error::Exception::NullPointerException("Null pointer exception".to_string()),
            ));
        }
        _ => {
            return Err(Throwable::Error(
                crate::common::error::JvmError::InternalError{message:"Internal error".to_string(),
                    line_number: line!(),
                    file_name: file!().to_string(),
            },
            ));
        }
    };
    let (owner, field_name, descriptor) = match field_ref {
        ConstantPoolInfo::Fieldref(class_index, name_and_type_index) => {
            let owner = this_class
                .class_name_at(*class_index)
                .ok_or_else(|| JvmError::class_format(&frame.class_name, "Invalid field owner", None))?;
            let (field_name, descriptor) =
                field_name_and_descriptor(this_class, *name_and_type_index)?;
            (owner, field_name, descriptor)
        }
        _ => panic!(),
    };

    let (_field_index, offset, data_type, access_flag, class_name) =
        metaspace.get_field_tupple(owner, field_name, descriptor)?;
    if access_flag & 0x0008 == 0 {
        frame.op_stack.push(read_value(heap, object_id, offset, &data_type));
    } else {
        frame
            .op_stack
            .push(metaspace.get_field_value_from_root(&class_name, &field_name.clone())?);
    }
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
        DataType::Reference(_) | DataType::Array { .. } => heap.get_field_ptr(id, offset)
            .map_or(StackFrameValue::Null, StackFrameValue::Reference),
        DataType::Unknown => unreachable!(),
    }
}

pub(crate) fn write_value(
    heap: &mut Heap, id: u32, offset: u32, ty: &DataType, value: StackFrameValue,
) -> Result<(), Throwable> {
    match ty {
        DataType::Int => heap.put_field_i32(id, offset, value::as_i32(&value)?),
        DataType::Long => heap.put_field_i64(id, offset, value::as_i64(&value)?),
        DataType::Float => heap.put_field_f32(id, offset, value::as_f32(&value)?),
        DataType::Double => heap.put_field_f64(id, offset, value::as_f64(&value)?),
        DataType::Byte | DataType::Boolean => heap.put_field_i8(id, offset, value::as_i8(&value)?),
        DataType::Char => heap.put_field_i16(id, offset, value::as_i32(&value)? as i16),
        DataType::Short => heap.put_field_i16(id, offset, value::as_i16(&value)?),
        DataType::Reference(_) | DataType::Array { .. } => heap.put_field_u32(id, offset, value::as_u32(&value)?),
        DataType::Unknown => unreachable!(),
    }
    Ok(())
}
