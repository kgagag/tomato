use std::collections::VecDeque;

use crate::{
    classloader::loader::Loader,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{
        heap::{ArrayView, Heap, UNRESOLVED_COMPONENT},
        metaspace::Metaspace,
    },
};

pub(crate) fn checked_length(length: i32) -> Result<u32, Throwable> {
    if length < 0 {
        return Err(Exception::NegativeArraySizeException(length.to_string()).into());
    }
    Ok(length as u32)
}

fn invalid(frame: &StackFrame, message: &str) -> JvmError {
    JvmError::class_format(&frame.class_name, message, Some(frame.pc as u32))
}

fn array_class_index(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<u16, Throwable> {
    let frame = stack.last().unwrap();
    let Some([_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(invalid(frame, "Truncated array instruction").into());
    };
    let index = u16::from_be_bytes([*hi, *lo]);
    space
        .classes
        .get(frame.class)
        .and_then(|class| class.class_name_at(index))
        .ok_or_else(|| invalid(frame, "Invalid array class constant"))?;
    super::access::resolve_type(stack, index, heap, space)?;
    Ok(index)
}

pub fn newarray(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let Some(atype @ 4..=11) = frame.code.get(frame.pc + 1).copied() else {
        return Err(invalid(frame, "Invalid newarray type").into());
    };
    let len = checked_length(frame.pop_int()?)?;
    let reference = heap.alloc(vm_stack, metaspace).basic_array(atype, len, 1)?;
    let frame = vm_stack.last_mut().unwrap();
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
    let index = array_class_index(vm_stack, heap, metaspace)?;
    let frame = vm_stack.last_mut().unwrap();
    let name = metaspace.classes[frame.class].class_name_at(index).unwrap();
    let len = checked_length(frame.pop_int()?)?;
    let reference = new_reference_array(
        metaspace.classes[frame.class].loader,
        name,
        &[len],
        heap,
        vm_stack,
        metaspace,
    )?;
    let frame = vm_stack.last_mut().unwrap();
    frame
        .op_stack
        .push(StackFrameValue::Reference(reference as u32));
    frame.pc += 3;
    Ok(())
}

pub(crate) fn new_reference_array(
    loader: Loader,
    class_name: &str,
    lengths: &[u32],
    heap: &mut Heap,
    stack: &[StackFrame],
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
    allocate_dimensions(
        heap,
        stack,
        metaspace,
        name.map(|n| (loader, n)),
        total,
        atype,
        lengths,
    )
}

fn allocate_array(
    heap: &mut Heap,
    stack: &[StackFrame],
    space: &Metaspace,
    name: Option<(Loader, &str)>,
    len: u32,
    depth: u8,
    atype: u8,
) -> Result<usize, Throwable> {
    if depth == 1 && atype != 12 {
        return heap.alloc(stack, space).basic_array(atype, len, depth);
    }
    let Some((loader, name)) = name else {
        return heap
            .alloc(stack, space)
            .reference_array(0, len, depth, atype);
    };
    let class_id = space
        .loaded(loader, name)
        .map(|id| id as u32)
        .unwrap_or(UNRESOLVED_COMPONENT);
    let array = heap
        .alloc(stack, space)
        .reference_array(class_id, len, depth, atype)?;
    if class_id == UNRESOLVED_COMPONENT {
        heap.unresolved_components
            .lock()
            .unwrap()
            .insert(array as u32, name.to_owned());
    }
    Ok(array)
}

pub fn multianewarray(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let index = array_class_index(vm_stack, heap, metaspace)?;
    let frame = vm_stack.last_mut().unwrap();
    let descriptor = metaspace.classes[frame.class].class_name_at(index).unwrap();
    let (rank, atype, name) = array_type(descriptor)
        .ok_or_else(|| invalid(frame, "Invalid multianewarray descriptor"))?;
    let dimensions = *frame
        .code
        .get(frame.pc + 3)
        .ok_or_else(|| invalid(frame, "Truncated multianewarray"))?;
    if dimensions == 0 || dimensions > rank || dimensions as usize > frame.op_stack.len() {
        return Err(invalid(frame, "Invalid multianewarray dimensions").into());
    }
    let first = frame.op_stack.len() - dimensions as usize;
    let mut lengths = Vec::with_capacity(dimensions as usize);
    for value in &frame.op_stack[first..] {
        let n = value
            .int_value()
            .ok_or_else(|| frame.verify_error("Expected int array length"))?;
        lengths.push(checked_length(n)?);
    }
    frame.op_stack.truncate(first);
    let loader = metaspace.classes[frame.class].loader;
    let root = allocate_dimensions(
        heap,
        vm_stack,
        metaspace,
        name.map(|n| (loader, n)),
        rank,
        atype,
        &lengths,
    )?;
    let frame = vm_stack.last_mut().unwrap();
    frame.op_stack.push(StackFrameValue::Reference(root as u32));
    frame.pc += 4;
    Ok(())
}

// 字节码和反射都只分配给定长度的前几维，其余元素保持 null。
pub(crate) fn allocate_dimensions(
    heap: &mut Heap,
    stack: &[StackFrame],
    metaspace: &Metaspace,
    name: Option<(Loader, &str)>,
    rank: u8,
    atype: u8,
    lengths: &[u32],
) -> Result<usize, Throwable> {
    build_dimensions(heap, rank, lengths, |heap, len, depth| {
        allocate_array(heap, stack, metaspace, name, len, depth, atype)
    })
}

// JIT 与解释器共用维度遍历和写屏障。机器码只能用不会在中途发起 GC 的分配器。
pub(crate) fn build_dimensions(
    heap: &mut Heap,
    rank: u8,
    lengths: &[u32],
    mut allocate: impl FnMut(&mut Heap, u32, u8) -> Result<usize, Throwable>,
) -> Result<usize, Throwable> {
    if lengths.is_empty() || lengths.len() > rank as usize {
        return Err(Exception::IllegalArgumentException("Invalid array dimensions".into()).into());
    }
    let root = allocate(heap, lengths[0], rank)?;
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
                let child = allocate(heap, lengths[i], rank - i as u8)?;
                heap.put_array_element(parent as u32, index as usize, child as u64);
                if i + 1 < lengths.len() {
                    queue.push_back(child);
                }
            }
        }
    }
    Ok(root)
}

// 指令决定访问的元素类型。多维数组的直接元素始终是引用。
#[derive(Clone, Copy)]
enum Element {
    Int,
    Long,
    Float,
    Double,
    Reference,
    ByteOrBoolean,
    Char,
    Short,
}

impl Element {
    fn accepts(self, atype: u8) -> bool {
        matches!(
            (self, atype),
            (Self::Int, 10)
                | (Self::Long, 11)
                | (Self::Float, 6)
                | (Self::Double, 7)
                | (Self::Reference, 12)
                | (Self::ByteOrBoolean, 4 | 8)
                | (Self::Char, 5)
                | (Self::Short, 9)
        )
    }
}

pub fn iastore(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace, Element::Int)
}

pub fn lastore(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace, Element::Long)
}
pub fn fastore(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace, Element::Float)
}

pub fn dastore(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace, Element::Double)
}

pub fn aastore(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace, Element::Reference)
}

pub fn bastore(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace, Element::ByteOrBoolean)
}

pub fn castore(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace, Element::Char)
}

pub fn sastore(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xastore(vm_stack, heap, metaspace, Element::Short)
}

pub(crate) fn checked_index(length: u32, index: i32) -> Result<usize, Throwable> {
    // 先用 Java 的有符号下标检查边界，避免负数转成巨大的 usize。
    let length = length as i32;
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

fn array_view<'a>(
    frame: &StackFrame,
    heap: &'a Heap,
    value: StackFrameValue,
) -> Result<ArrayView<'a>, Throwable> {
    match value {
        StackFrameValue::Reference(id) => heap
            .array_view(id)
            .ok_or_else(|| frame.verify_error("Expected array reference")),
        StackFrameValue::Null => Err(Exception::null_pointer("Null array").into()),
        _ => Err(frame.verify_error("Expected array reference")),
    }
}

fn xastore(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
    element: Element,
) -> Result<(), Throwable> {
    use StackFrameValue::*;
    let frame = vm_stack.last_mut().unwrap();
    let &[reference, index, value] = frame.operands()?;
    let index = index
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    let array = array_view(frame, heap, reference)?;
    let index = checked_index(array.len, index)?;
    let atype = array.kind;
    if !element.accepts(atype) {
        return Err(frame.verify_error("Store instruction does not match array type"));
    }
    let invalid = || frame.verify_error("Invalid array store operand");
    let bits = match (atype, value) {
        (4, v) => (v.int_value().ok_or_else(invalid)? & 1) as u64,
        (5 | 8 | 9 | 10, v) => v.int_value().ok_or_else(invalid)? as u64,
        (6, Float(v)) => v.to_bits() as u64,
        (7, Double(v)) => v.to_bits(),
        (11, Long(v)) => v as u64,
        (12, Reference(id)) => {
            super::opcode_instanceof::check_store(array.id, id, heap, metaspace)?;
            id as u64
        }
        (12, Null) => 0,
        _ => return Err(invalid()),
    };
    array.put(index, bits);
    frame.op_stack.truncate(frame.op_stack.len() - 3);
    frame.pc += 1;
    Ok(())
}

pub fn iaload(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace, Element::Int)
}

pub fn laload(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace, Element::Long)
}

pub fn faload(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace, Element::Float)
}

pub fn daload(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace, Element::Double)
}

pub fn aaload(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace, Element::Reference)
}

pub fn baload(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace, Element::ByteOrBoolean)
}

pub fn caload(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace, Element::Char)
}

pub fn saload(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    xaload(vm_stack, heap, metaspace, Element::Short)
}

pub fn arraylength(vm_stack: &mut [StackFrame], heap: &mut Heap) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let array = array_view(frame, heap, frame.operands::<1>()?[0])?;
    frame.replace_top(StackFrameValue::Int(array.len as i32));
    frame.pc += 1;
    Ok(())
}

fn xaload(
    vm_stack: &mut [StackFrame],
    heap: &mut Heap,
    _metaspace: &mut Metaspace,
    element: Element,
) -> Result<(), Throwable> {
    use StackFrameValue::*;
    let frame = vm_stack.last_mut().unwrap();
    let &[reference, index] = frame.operands()?;
    let index = index
        .int_value()
        .ok_or_else(|| frame.verify_error("Expected int"))?;
    let array = array_view(frame, heap, reference)?;
    let index = checked_index(array.len, index)?;
    let atype = array.kind;
    if !element.accepts(atype) {
        return Err(frame.verify_error("Load instruction does not match array type"));
    }
    let value = match (atype, array.get(index)) {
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
    frame.replace_pair(value);
    Ok(())
}
