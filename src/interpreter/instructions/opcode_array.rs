use std::collections::VecDeque;

use crate::{
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::{as_i32, StackFrameValue},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub(crate) fn checked_length(value: StackFrameValue) -> Result<u32, Throwable> {
    let length = as_i32(&value)?;
    if length < 0 {
        return Err(Exception::NegativeArraySizeException(length.to_string()).into());
    }
    Ok(length as u32)
}

fn invalid(frame: &StackFrame, message: &str) -> JvmError {
    JvmError::class_format(&frame.class_name, message, Some(frame.pc as u32))
}

fn array_class<'a>(frame: &StackFrame, space: &'a Metaspace) -> Result<&'a str, Throwable> {
    let Some([_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(invalid(frame, "Truncated array instruction").into());
    };
    space
        .classes
        .get(frame.class)
        .and_then(|class| class.class_name_at(u16::from_be_bytes([*hi, *lo])))
        .map(String::as_str)
        .ok_or_else(|| invalid(frame, "Invalid array class constant").into())
}

pub fn newarray(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    _metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let Some(atype @ 4..=11) = frame.code.get(frame.pc + 1).copied() else {
        return Err(invalid(frame, "Invalid newarray type").into());
    };
    let len = checked_length(pop_operand(frame)?)?;
    let reference = heap.create_basic_array(atype, len, 1)?;
    frame
        .op_stack
        .push(StackFrameValue::Reference(reference as u32));
    frame.pc += 2;
    Ok(())
}

// Class.forName 和数组指令共用解析规则。返回总维数、基础元素类型和引用类名。
pub(crate) fn array_type(descriptor: &str) -> Option<(u8, u8, Option<&str>)> {
    let base = descriptor.trim_start_matches('[');
    let rank = u8::try_from(descriptor.len() - base.len()).ok()?;
    if rank == 0 {
        return None;
    }
    let atype = match base {
        "Z" => 4,
        "C" => 5,
        "F" => 6,
        "D" => 7,
        "B" => 8,
        "S" => 9,
        "I" => 10,
        "J" => 11,
        _ => {
            let name = base.strip_prefix('L')?.strip_suffix(';')?;
            if name.contains(['[', ';', '.']) || name.split('/').any(str::is_empty) {
                return None;
            }
            return Some((rank, 12, Some(name)));
        }
    };
    Some((rank, atype, None))
}

pub fn anewarray(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let name = array_class(frame, metaspace)?;
    let len = checked_length(pop_operand(frame)?)?;
    let reference = new_reference_array(name, &[len], heap, metaspace)?;
    frame
        .op_stack
        .push(StackFrameValue::Reference(reference as u32));
    frame.pc += 3;
    Ok(())
}

pub(crate) fn new_reference_array(
    class_name: &str,
    lengths: &[u32],
    heap: &mut Heap,
    metaspace: &Metaspace,
) -> Result<usize, Throwable> {
    // 元素本身可以是数组，例如 new int[2][] 的元素类型是 [I。
    let (rank, atype, name) = if class_name.starts_with('[') {
        array_type(class_name)
            .ok_or_else(|| Exception::IllegalArgumentException("Invalid array type".into()))?
    } else {
        (0, 12, Some(class_name))
    };
    let total = u8::try_from(rank as usize + lengths.len())
        .map_err(|_| Exception::IllegalArgumentException("Too many array dimensions".into()))?;
    allocate_dimensions(heap, metaspace, name, total, atype, lengths)
}

fn allocate_array(
    heap: &mut Heap,
    space: &Metaspace,
    name: Option<&str>,
    len: u32,
    depth: u8,
    atype: u8,
) -> Result<usize, Throwable> {
    if depth == 1 && atype != 12 {
        return heap.create_basic_array(atype, len, depth);
    }
    let class_id = name.and_then(|n| space.class_map.get(n)).copied();
    let array = heap.create_reference_array(class_id.unwrap_or(0) as u32, len, depth, atype)?;
    if let (Some(name), None) = (name, class_id) {
        heap.unresolved_components
            .insert(array as u32, name.to_owned());
    }
    Ok(array)
}

pub fn multianewarray(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let (rank, atype, name) = array_type(array_class(frame, metaspace)?)
        .ok_or_else(|| invalid(frame, "Invalid multianewarray descriptor"))?;
    let dimensions = *frame
        .code
        .get(frame.pc + 3)
        .ok_or_else(|| invalid(frame, "Truncated multianewarray"))?;
    if dimensions == 0 || dimensions > rank || dimensions as usize > frame.op_stack.len() {
        return Err(invalid(frame, "Invalid multianewarray dimensions").into());
    }
    let first = frame.op_stack.len() - dimensions as usize;
    let lengths = frame
        .op_stack
        .drain(first..)
        .map(checked_length)
        .collect::<Result<Vec<_>, _>>()?;
    let root = allocate_dimensions(heap, metaspace, name, rank, atype, &lengths)?;
    frame.op_stack.push(StackFrameValue::Reference(root as u32));
    frame.pc += 4;
    Ok(())
}

// 字节码和反射都只分配给定长度的前几维，其余元素保持 null。
pub(crate) fn allocate_dimensions(
    heap: &mut Heap,
    metaspace: &Metaspace,
    name: Option<&str>,
    rank: u8,
    atype: u8,
    lengths: &[u32],
) -> Result<usize, Throwable> {
    if lengths.is_empty() || lengths.len() > rank as usize {
        return Err(Exception::IllegalArgumentException("Invalid array dimensions".into()).into());
    }
    let root = allocate_array(heap, metaspace, name, lengths[0], rank, atype)?;
    if lengths.len() == 1 {
        return Ok(root);
    }
    let mut queue = VecDeque::from([root]);
    for i in 1..lengths.len() {
        if queue.is_empty() {
            break;
        }
        for _ in 0..queue.len() {
            let parent = queue.pop_front().unwrap();
            for index in 0..lengths[i - 1] {
                let child =
                    allocate_array(heap, metaspace, name, lengths[i], rank - i as u8, atype)?;
                heap.put_array_element(parent as u32, index as usize, child as u64);
                if i + 1 < lengths.len() {
                    queue.push_back(child);
                }
            }
        }
    }
    Ok(root)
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
        return Err(Exception::array_index_out_of_bounds(
            index,
            length,
            "Array index out of bounds",
        )
        .into());
    }
    Ok(index as usize)
}

fn pop_operand(frame: &mut StackFrame) -> Result<StackFrameValue, Throwable> {
    frame
        .op_stack
        .pop()
        .ok_or_else(|| invalid(frame, "Missing array operand").into())
}

fn pop_array(frame: &mut StackFrame, heap: &Heap) -> Result<u32, Throwable> {
    match pop_operand(frame)? {
        StackFrameValue::Reference(id) if heap.is_array(id as usize) => Ok(id),
        StackFrameValue::Null => Err(Exception::null_pointer("Null array").into()),
        _ => Err(invalid(frame, "Expected array reference").into()),
    }
}

fn xastore(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    use StackFrameValue::*;
    let frame = vm_stack.last_mut().unwrap();
    let value = pop_operand(frame)?;
    let index = pop_operand(frame)?;
    let array = pop_array(frame, heap)?;
    let index = checked_index(heap, array, index)?;
    let (_, atype, rank) = heap.get_array_info(array);
    if (rank > 1 || atype == 12) != matches!(value, Reference(_) | Null) {
        return Err(invalid(frame, "Invalid array store operand").into());
    }
    let bits = match value {
        Byte(v) => v as u64,
        Char(v) => v as u64,
        Double(v) => v.to_bits(),
        Float(v) => v.to_bits() as u64,
        Int(v) => v as u64,
        Long(v) => v as u64,
        Short(v) => v as u64,
        Boolean(v) => v as u64,
        U32(v) => v as u64,
        U64(v) => v,
        CHARACTER(v) => v as u64,
        Reference(id) => {
            super::opcode_instanceof::check_store(array, id, heap, metaspace)?;
            id as u64
        }
        Null => 0,
    };
    heap.put_array_element(array, index, bits);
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
    let frame = vm_stack.last_mut().unwrap();
    let array = pop_array(frame, heap)?;
    frame
        .op_stack
        .push(StackFrameValue::Int(heap.get_array_length(array) as i32));
    frame.pc += 1;
    Ok(())
}

fn xaload(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    _metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    use StackFrameValue::*;
    let frame = vm_stack.last_mut().unwrap();
    let index = pop_operand(frame)?;
    let array = pop_array(frame, heap)?;
    let index = checked_index(heap, array, index)?;
    let value = match heap.get_array_element(array, index) {
        (4, Some(v)) => Boolean(v != 0),
        // caload 零扩展 UTF-16 码元，保留未配对的代理项。
        (5, Some(v)) => Int(v as u16 as i32),
        (6, Some(v)) => Float(f32::from_bits(v as u32)),
        (7, Some(v)) => Double(f64::from_bits(v)),
        (8, Some(v)) => Byte(v as i8),
        (9, Some(v)) => Short(v as i16),
        (10, Some(v)) => Int(v as i32),
        (11, Some(v)) => Long(v as i64),
        (12, Some(id)) => Reference(id as u32),
        (12, None) => Null,
        _ => return Err(invalid(frame, "Invalid array element").into()),
    };
    frame.op_stack.push(value);
    frame.pc += 1;
    Ok(())
}
