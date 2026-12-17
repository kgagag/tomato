use std::collections::VecDeque;

use log::info;

use crate::{
    classfile::class::ConstantPoolInfo,
    common::{
        error::{Exception, Throwable},
        param::DataType,
        stack_frame::StackFrame,
        value::{as_i32, StackFrameValue},
    },
    runtime::{
        heap::{self, Heap},
        metaspace::Metaspace,
    },
    utils::u8c::u8s_to_u16,
};

pub(crate) fn checked_length(value: StackFrameValue) -> Result<u32, Throwable> {
    let length = as_i32(&value)?;
    if length < 0 {
        return Err(Exception::NegativeArraySizeException(length.to_string()).into());
    }
    Ok(length as u32)
}

pub fn newarray(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let frame = &mut vm_stack[frame_index];
    let len = checked_length(frame.op_stack.pop().unwrap())?;
    let atype = frame.code.get(frame.pc + 1).unwrap();
    let reference = heap.create_basic_array(*atype, len,  1)?;
    frame
        .op_stack
        .push(StackFrameValue::Reference(reference as u32));
    frame.pc += 2;
    Ok(())
}

pub(super) fn extract_array_base_type_info(descriptor: &str) -> Option<(u8, Option<String>)> {
    // 跳过所有的'['，找到第一个非数组的字符
    let start_pos = descriptor.chars().position(|c| c != '[').unwrap_or(0);

    let remaining = &descriptor[start_pos..];
    let first_char = remaining.chars().next()?;

    match first_char {
        'Z' => Some((4, None)),  // boolean
        'C' => Some((5, None)),  // char
        'F' => Some((6, None)),  // float
        'D' => Some((7, None)),  // double
        'B' => Some((8, None)),  // byte
        'S' => Some((9, None)),  // short
        'I' => Some((10, None)), // int
        'J' => Some((11, None)), // long
        'L' => {
            // 提取类名：L<class>; 格式
            // 去掉开头的'L'和结尾的';'
            if remaining.ends_with(';') && remaining.len() > 2 {
                let class_name = &remaining[1..remaining.len() - 1];
                Some((12, Some(class_name.to_string())))
            } else {
                // 无效的类描述符
                panic!("Invalid class descriptor")
            }
        }
        _ => None, // 不支持的描述符
    }
}

pub fn anewarray(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let (class_name, len) = {
        let frame = &mut vm_stack[frame_index];
        let len = checked_length(frame.op_stack.pop().unwrap())?;
        let this_class: &crate::classfile::class::Class = &metaspace.classes[frame.class];
        let index: u16 = u8s_to_u16(&frame.code[frame.pc + 1..frame.pc + 3]);
        let class_constant = &this_class.constant_pool[index as usize];
        match class_constant {
            ConstantPoolInfo::Class(name_index) => {
                let class_utf8_attr: &ConstantPoolInfo =
                    &this_class.constant_pool[*name_index as usize];
                match class_utf8_attr {
                    ConstantPoolInfo::Utf8(class_name_str) => (class_name_str.clone(), len),
                    _ => panic!("class constant not found"),
                }
            }
            _ => panic!("class constant not found"),
        }
    };

    let reference = new_reference_array(class_name, len, heap, metaspace)?;
    vm_stack[frame_index]
        .op_stack
        .push(StackFrameValue::Reference(reference as u32));
    vm_stack[frame_index].pc += 3;
    Ok(())
}

pub(crate) fn new_reference_array(
    class_name: String,
    len: u32,
    heap: &mut Heap,
    metaspace: &Metaspace,
) -> Result<usize, Throwable> {
    // anewarray 的操作数可能已经是数组描述符，例如 new int[2][] 的 [I。
    let (atype, dimension, name) = if class_name.starts_with('[') {
        let rank = class_name.bytes().take_while(|&b| b == b'[').count();
        if rank >= 255 {
            return Err(Exception::IllegalArgumentException("Too many array dimensions".into()).into());
        }
        let (atype, name) = extract_array_base_type_info(&class_name)
            .ok_or_else(|| Exception::IllegalArgumentException("Invalid array type".into()))?;
        (atype, (rank + 1) as u8, name)
    } else {
        (12, 1, Some(class_name))
    };
    allocate_array(heap, metaspace, name.as_deref(), len, dimension, atype)
}

fn allocate_array(
    heap: &mut Heap, space: &Metaspace, name: Option<&str>, len: u32, depth: u8, atype: u8,
) -> Result<usize, Throwable> {
    if depth == 1 && atype != 12 {
        return heap.create_basic_array(atype, len, depth);
    }
    let class_id = name.and_then(|n| space.class_map.get(n)).copied();
    let array = heap.create_reference_array(class_id.unwrap_or(0) as u32, len, depth, atype)?;
    if let (Some(name), None) = (name, class_id) {
        heap.unresolved_components.insert(array as u32, name.to_owned());
    }
    Ok(array)
}

pub fn multianewarray(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let (atype, rank, dimensions, array_class_name) = {
        let frame = &mut vm_stack[frame_index];
        let index = u8s_to_u16(&frame.code[frame.pc + 1..frame.pc + 3]);
        let this_class = &metaspace.classes[frame.class];
        let attr = &this_class.constant_pool[index as usize];
        match attr {
            ConstantPoolInfo::Class(i) => {
                let class_utf8_attr: &ConstantPoolInfo = &this_class.constant_pool[*i as usize];
                match class_utf8_attr {
                    ConstantPoolInfo::Utf8(class_name_str) => {
                        let (atype, array_class_name) =
                            extract_array_base_type_info(&class_name_str).unwrap();
                        let rank = class_name_str.bytes().take_while(|&b| b == b'[').count() as u8;
                        (atype, rank, frame.code[frame.pc + 3], array_class_name)
                    }
                    _ => panic!(),
                }
            }
            _ => panic!(),
        }
    };

    if dimensions == 0 || dimensions > rank {
        let frame = &vm_stack[frame_index];
        return Err(crate::common::error::JvmError::class_format(
            &frame.class_name, "Invalid multianewarray dimensions", Some(frame.pc as u32),
        ).into());
    }
    // 描述符决定数组类型，指令只指定实际分配的前几维。
    let stack = &mut vm_stack[frame_index].op_stack;
    let first = stack.len() - dimensions as usize;
    let lengths = stack
        .drain(first..)
        .map(checked_length)
        .collect::<Result<Vec<_>, _>>()?;
    let allocate = |heap: &mut Heap, depth: u8, len: u32| {
        allocate_array(heap, metaspace, array_class_name.as_deref(), len, depth, atype)
    };

    let root = allocate(heap, rank, lengths[0])?;
    let mut queue = VecDeque::from([root]);
    for i in 1..dimensions as usize {
        if queue.is_empty() {
            break;
        }
        for _ in 0..queue.len() {
            let parent = queue.pop_front().unwrap();
            for index in 0..lengths[i - 1] {
                let child = allocate(heap, rank - i as u8, lengths[i])?;
                heap.put_array_element(parent as u32, index as usize, child as u64);
                if i + 1 < lengths.len() {
                    queue.push_back(child);
                }
            }
        }
    }
    vm_stack[frame_index].op_stack.push(StackFrameValue::Reference(root as u32));
    vm_stack[frame_index].pc += 4;
    Ok(())
}

pub fn iastore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn lastore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace)?;
    Ok(())
}
pub fn fastore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn dastore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn aastore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn bastore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn castore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn sastore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace)?;
    Ok(())
}

fn checked_index(heap: &Heap, array: u32, index: StackFrameValue) -> Result<usize, Throwable> {
    // 先用 Java 的有符号下标检查边界，避免负数转成巨大的 usize。
    let index = as_i32(&index)?;
    let length = heap.get_array_length(array) as i32;
    if index < 0 || index >= length {
        return Err(
            Exception::array_index_out_of_bounds(index, length, "Array index out of bounds").into(),
        );
    }
    Ok(index as usize)
}

fn xastore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let frame = &mut vm_stack[frame_index];
    let v: StackFrameValue = frame.op_stack.pop().unwrap();
    let index = frame.op_stack.pop().unwrap();
    let array = frame.op_stack.pop().unwrap();
    if array == StackFrameValue::Null {
        return Err(Exception::null_pointer("Null pointer exception").into());
    }
    match array {
        StackFrameValue::Reference(reference_id) => {
            let index = checked_index(heap, reference_id, index)?;
            //todo 实现不同类型的put_basic_array_element
            match v {
                StackFrameValue::Byte(val) => {
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::Char(val) => {
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::Double(val) => {
                    heap.put_array_element(reference_id, index, val.to_bits());
                }
                StackFrameValue::Float(val) => {
                    heap.put_array_element(reference_id, index, val.to_bits() as u64);
                }
                StackFrameValue::Int(val) => {
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::Long(val) => {
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::Short(val) => {
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::Boolean(val) => {
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::U32(val) => {
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::U64(val) => {
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::CHARACTER(val) => {
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::Reference(val) => {
                    super::opcode_instanceof::check_store(reference_id, val, heap, metaspace)?;
                    heap.put_array_element(reference_id, index, val as u64);
                }
                StackFrameValue::Null => {
                    heap.put_array_element(reference_id, index, 0);
                }
                _ => panic!(""),
            }
        }
        _ => panic!(),
    }
    frame.pc += 1;
    Ok(())
}

pub fn iaload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn laload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn faload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn daload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn aaload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn baload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn caload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn saload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace)?;
    Ok(())
}

pub fn arraylength(vm_stack: &mut Vec<StackFrame>, heap: &mut Heap) -> Result<(), Throwable> {
    let frame_index: usize = vm_stack.len() - 1;
    let frame: &mut StackFrame = &mut vm_stack[frame_index];
    let v = frame.op_stack.pop().unwrap();
    //info!("v = {:?}",v);
    match v {
        StackFrameValue::Reference(reference) => frame
            .op_stack
            .push(StackFrameValue::U32(heap.get_array_length(reference))),
        StackFrameValue::Null=>{
            return Err(Throwable::Exception(
               crate::common::error::Exception::NullPointerException("java/lang/NullPointerException".to_string())
            ));
        }
        _ => {
            return Err(Throwable::Error(crate::common::error::JvmError::UnknownError("unknown error".to_string())));
        }
    }
    frame.pc += 1;
    Ok(())
}

fn xaload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let frame = &mut vm_stack[frame_index];
    let index = frame.op_stack.pop().unwrap();
    let array = frame.op_stack.pop().unwrap();
    if array == StackFrameValue::Null {
        return Err(Exception::null_pointer("Null pointer exception").into());
    }
    match array {
        StackFrameValue::Reference(reference_id) => {
            let index = checked_index(heap, reference_id, index)?;
            let (atype, value) = heap.get_array_element(reference_id, index);
            match atype {
                4 => {
                    if value.is_none() {
                       return  Err(Throwable::Exception(
                            crate::common::error::Exception::NullPointerException(
                                "null pointer exception".to_owned(),
                            ),
                        ))
                    };
                    // boolean
                    frame
                        .op_stack
                        .push(StackFrameValue::Boolean(value.unwrap() != 0));
                }
                5 => {
                    if value.is_none() {
                      return  Err(Throwable::Exception(
                            crate::common::error::Exception::NullPointerException(
                                "null pointer exception".to_owned(),
                            ),
                        ))
                    }
                    // caload 零扩展一个 UTF-16 码元，包括单独的代理项。
                    frame.op_stack.push(StackFrameValue::Int(value.unwrap() as u16 as i32));
                }
                6 => {
                    if value.is_none() {
                    return    Err(Throwable::Exception(
                            crate::common::error::Exception::NullPointerException(
                                "null pointer exception".to_owned(),
                            ),
                        ))
                    }
                    // float
                    frame
                        .op_stack
                        .push(StackFrameValue::Float(f32::from_bits(value.unwrap() as u32)));
                }
                7 => {
                    if value.is_none() {
                     return   Err(Throwable::Exception(
                            crate::common::error::Exception::NullPointerException(
                                "null pointer exception".to_owned(),
                            ),
                        ))
                    }
                    // double
                    frame
                        .op_stack
                        .push(StackFrameValue::Double(f64::from_bits(value.unwrap())));
                }
                8 => {
                    if value.is_none() {
                      return  Err(Throwable::Exception(
                            crate::common::error::Exception::NullPointerException(
                                "null pointer exception".to_owned(),
                            ),
                        ))
                    }
                    // byte
                    frame.op_stack.push(StackFrameValue::Byte(value.unwrap() as i8));
                }
                9 => {
                    if value.is_none() {
                       return Err(Throwable::Exception(
                            crate::common::error::Exception::NullPointerException(
                                "null pointer exception".to_owned(),
                            ),
                        ))
                    }
                    // short
                    frame.op_stack.push(StackFrameValue::Short(value.unwrap() as i16));
                }
                10 => {
                    if value.is_none() {
                       return Err(Throwable::Exception(
                            crate::common::error::Exception::NullPointerException(
                                "null pointer exception".to_owned(),
                            ),
                        ))
                    }
                    // int
                    frame.op_stack.push(StackFrameValue::Int(value.unwrap() as i32));
                }
                11 => {
                    if value.is_none() {
                       return Err(Throwable::Exception(
                            crate::common::error::Exception::NullPointerException(
                                "null pointer exception".to_owned(),
                            ),
                        ))
                    }
                    // long
                    frame.op_stack.push(StackFrameValue::Long(value.unwrap() as i64));
                }
                12 => {
                    if value.is_none() {
                       frame
                        .op_stack
                        .push(StackFrameValue::Null);
                    }else{
                        frame
                            .op_stack
                            .push(StackFrameValue::Reference(value.unwrap() as u32));
                        }
                }
                _ => panic!("wrong atype"),
            }
        }
        _ => panic!(),
    }
    frame.pc += 1;
    Ok(())
}
