use crate::{
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};
use std::ops::Range;

const ARRAY_TYPE_CHAR: u8 = 5;
const ARRAY_TYPE_BYTE: u8 = 8;

fn input(
    frame: &mut StackFrame,
    heap: &Heap,
    expected: u8,
) -> Result<(u32, Range<usize>), Throwable> {
    let len = frame.pop_int()?;
    let off = frame.pop_int()?;
    let StackFrameValue::Reference(id) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("StringCoding input").into());
    };
    if !heap.is_array(id as usize) || heap.get_array_info(id) != (None, expected, 1) {
        return Err(
            Exception::IllegalArgumentException("Invalid StringCoding array".into()).into(),
        );
    }
    let capacity = heap.get_array_length(id) as i32;
    if off < 0 || len < 0 || off > capacity - len {
        return Err(
            Exception::array_index_out_of_bounds(off, capacity, "Invalid string range").into(),
        );
    }
    Ok((id, off as usize..(off + len) as usize))
}

pub fn encode0(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let (src, range) = input(frame, heap, ARRAY_TYPE_CHAR)?;
    let units = range.map(|i| heap.get_basic_array_element(src, i).1.unwrap() as u16);
    // Java 默认 UTF-8 编码用 '?' 替换未配对的代理项。
    let text: String = char::decode_utf16(units)
        .map(|ch| ch.unwrap_or('?'))
        .collect();
    let dst = heap.alloc(vm_stack, metaspace).basic_array(ARRAY_TYPE_BYTE, text.len() as u32, 1)? as u32;
    for (i, byte) in text.bytes().enumerate() {
        heap.put_basic_array_element(dst, i, u64::from(byte));
    }
    vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(dst));
    Ok(())
}

pub fn decode0(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let (src, range) = input(frame, heap, ARRAY_TYPE_BYTE)?;
    let bytes: Vec<u8> = range
        .map(|i| heap.get_basic_array_element(src, i).1.unwrap() as u8)
        .collect();
    let text = String::from_utf8_lossy(&bytes);
    let len = text.encode_utf16().count();
    let dst = heap.alloc(vm_stack, metaspace).basic_array(ARRAY_TYPE_CHAR, len as u32, 1)? as u32;
    for (i, unit) in text.encode_utf16().enumerate() {
        heap.put_basic_array_element(dst, i, u64::from(unit));
    }
    vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(dst));
    Ok(())
}
