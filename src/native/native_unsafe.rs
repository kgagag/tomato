use super::native_access::{class_name, member};
use crate::{
    classfile::class::FieldAccessFlag,
    common::{
        error::{Exception, Throwable},
        param::DataType,
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Long, Null, Reference},
    },
    interpreter::instructions::{
        opcode_field::{read_value, write_value},
        opcode_instanceof::check_store,
    },
    runtime::{
        heap::{Heap, ARRAY_HEADER_SIZE_BASIC, ARRAY_HEADER_SIZE_REFERENCE},
        metaspace::Metaspace,
    },
};

// 静态字段以声明类的 Class 为基址。高位区分静态字段表序号和 Class 自身的实例字段偏移。
const STATIC: u32 = 1 << 31;

fn invalid() -> Exception {
    Exception::IllegalArgumentException("Invalid Unsafe type or offset".into())
}

pub(super) fn layout(
    frame: &mut StackFrame,
    heap: &Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    if op == "addressSize" {
        frame.pop_reference()?;
        frame.op_stack.push(Int(4)); // Tomato 堆地址为 32 位
        return Ok(());
    }
    let Reference(arg) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("Unsafe layout").into());
    };
    frame.pop_reference()?;
    if op == "objectFieldOffset" || op == "staticFieldOffset" {
        let is_static = op == "staticFieldOffset";
        let (owner, slot) = member(arg, heap, space)?;
        let field = space.classes[space.class_id(&owner)]
            .field_info
            .values()
            .nth(slot)
            .filter(|f| FieldAccessFlag::Static.is_set(f.access_flag) == is_static)
            .ok_or_else(invalid)?;
        let offset = if is_static {
            STATIC | slot as u32
        } else {
            field.offset
        };
        frame.op_stack.push(Long(offset.into()));
        return Ok(());
    }
    let (base, scale) = match class_name(arg, heap, space)?.as_str() {
        "[Z" | "[B" => (ARRAY_HEADER_SIZE_BASIC, 1),
        "[S" | "[C" => (ARRAY_HEADER_SIZE_BASIC, 2),
        "[I" | "[F" => (ARRAY_HEADER_SIZE_BASIC, 4),
        "[J" | "[D" => (ARRAY_HEADER_SIZE_BASIC, 8),
        name if name.starts_with("[L") || name.starts_with("[[") => {
            (ARRAY_HEADER_SIZE_REFERENCE, 4)
        }
        _ => return Err(invalid().into()),
    };
    frame.op_stack.push(Int(if op == "arrayBaseOffset" {
        base as i32
    } else {
        scale
    }));
    Ok(())
}

// 偏移只在目标对象内有效。沿继承链核对实例字段，不能越过对象边界。
fn field_type(space: &Metaspace, class_id: usize, offset: u32) -> Result<&DataType, Throwable> {
    let mut class = &space.classes[class_id];
    loop {
        if let Some(field) = class
            .field_info
            .values()
            .find(|f| f.offset == offset && !FieldAccessFlag::Static.is_set(f.access_flag))
        {
            return Ok(&field.data_type);
        }
        if class.super_class_name.is_empty() {
            return Err(invalid().into());
        }
        class = &space.classes[class.super_class_id];
    }
}

fn check_kind(ty: &DataType, op: &str) -> Result<(), Throwable> {
    let kind = match ty {
        DataType::Int => "Int",
        DataType::Long => "Long",
        DataType::Boolean => "Boolean",
        DataType::Char => "Char",
        DataType::Byte => "Byte",
        DataType::Short => "Short",
        DataType::Float => "Float",
        DataType::Double => "Double",
        DataType::Reference(_) | DataType::Array { .. } => "Object",
        _ => return Err(invalid().into()),
    };
    if op.contains(kind) {
        Ok(())
    } else {
        Err(invalid().into())
    }
}

enum Slot<'a> {
    Field(&'a DataType),
    Primitive(usize),
    Object(usize),
}

// 数组偏移必须落在对应类型的元素起点，禁止越界和跨类型访问。
fn array_slot(heap: &Heap, id: u32, offset: u32, op: &str) -> Result<Slot<'static>, Throwable> {
    let (_, kind, depth) = heap.get_array_info(id);
    let (base, scale) = match (kind, depth) {
        (10, 1) if op.contains("Int") => (ARRAY_HEADER_SIZE_BASIC, 4),
        (11, 1) if op.contains("Long") => (ARRAY_HEADER_SIZE_BASIC, 8),
        _ if (kind == 12 || depth > 1) && op.contains("Object") => (ARRAY_HEADER_SIZE_REFERENCE, 4),
        _ => return Err(invalid().into()),
    };
    let bytes = offset.checked_sub(base).ok_or_else(invalid)?;
    if bytes % scale != 0 || bytes / scale >= heap.get_array_length(id) {
        return Err(invalid().into());
    }
    let index = (bytes / scale) as usize;
    Ok(if base == ARRAY_HEADER_SIZE_BASIC {
        Slot::Primitive(index)
    } else {
        Slot::Object(index)
    })
}

// 普通 int/long 读写允许非对齐访问 byte[] 和 char[]。先检查整个区间，
// 避免跨对象或只写入一部分。volatile 和 CAS 仍要求类型匹配。
fn byte_range(heap: &Heap, id: u32, offset: u32, len: usize) -> Result<(usize, usize), Throwable> {
    let start = offset
        .checked_sub(ARRAY_HEADER_SIZE_BASIC)
        .ok_or_else(invalid)? as usize;
    let width = match heap.get_array_info(id) {
        (None, 8, 1) => 1,
        (None, 5, 1) => 2,
        _ => return Err(invalid().into()),
    };
    if start.checked_add(len).ok_or_else(invalid)? > heap.get_array_length(id) as usize * width {
        return Err(invalid().into());
    }
    Ok((start, width))
}

fn put_bytes(heap: &mut Heap, id: u32, offset: u32, data: &[u8]) -> Result<(), Throwable> {
    let (start, width) = byte_range(heap, id, offset, data.len())?;
    for (i, &byte) in data.iter().enumerate() {
        let pos = start + i;
        if width == 1 {
            heap.put_basic_array_element(id, pos, byte.into());
        } else {
            let unit = heap.get_basic_array_element(id, pos / 2).1.unwrap() as u16;
            let mut pair = unit.to_ne_bytes();
            pair[pos % 2] = byte;
            heap.put_basic_array_element(id, pos / 2, u16::from_ne_bytes(pair).into());
        }
    }
    Ok(())
}

fn bytes<const N: usize>(heap: &Heap, id: u32, offset: u32) -> Result<[u8; N], Throwable> {
    let (start, width) = byte_range(heap, id, offset, N)?;
    Ok(std::array::from_fn(|i| {
        let pos = start + i;
        let unit = heap.get_basic_array_element(id, pos / width).1.unwrap();
        if width == 1 {
            unit as u8
        } else {
            (unit as u16).to_ne_bytes()[pos % 2]
        }
    }))
}

// 实例和数组的 CAS 必须与解释器和 JIT 使用同一个原子字。
pub(super) fn atomic(
    frame: &mut StackFrame,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let cas = op.starts_with("compareAndSwap");
    // bipush、sipush 等指令可能保留了窄整数类型，CAS 必须按 Java int 比较。
    let mut operand = || {
        if op.contains("Object") {
            frame.pop_reference()
        } else if op.contains("Long") {
            frame.pop_long().map(Long)
        } else if op.contains("Float") {
            frame
                .pop_float()
                .map(crate::common::value::StackFrameValue::Float)
        } else if op.contains("Double") {
            frame
                .pop_double()
                .map(crate::common::value::StackFrameValue::Double)
        } else {
            frame.pop_int().map(Int)
        }
    };
    let update = if cas || op.starts_with("put") {
        Some(operand()?)
    } else {
        None
    };
    let expected = if cas { Some(operand()?) } else { None };
    let offset = frame.pop_long()?;
    let offset = u32::try_from(offset).map_err(|_| invalid())?;
    let Reference(id) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("Unsafe receiver").into());
    };
    frame.pop_reference()?;

    if offset & STATIC != 0 {
        if heap.is_array(id as usize)
            || space.classes[heap.get_object_class_id(id as usize)? as usize].class_name
                != "java/lang/Class"
        {
            return Err(invalid().into());
        }
        let name = class_name(id, heap, space)?;
        let index = *space
            .class_map
            .read()
            .unwrap()
            .get(&name)
            .ok_or_else(invalid)?;
        let field = space.classes[index]
            .field_info
            .iter()
            .nth((offset ^ STATIC) as usize)
            .map(|(_, f)| f)
            .filter(|f| FieldAccessFlag::Static.is_set(f.access_flag))
            .ok_or_else(invalid)?;
        check_kind(&field.data_type, op)?;
        let mut current = field.value.lock().unwrap();
        if let Some(value) = update {
            if let Some(old) = expected {
                frame.op_stack.push(Int((*current == old) as i32));
                if *current != old {
                    return Ok(());
                }
            }
            *current = value
                .narrow_int(field.descriptor.as_bytes()[0])
                .unwrap_or(value);
        } else {
            frame.op_stack.push(*current);
        }
        return Ok(());
    }

    let slot = if heap.is_array(id as usize) {
        if matches!(heap.get_array_info(id), (None, 8 | 5, 1)) {
            match (op, update) {
                ("getInt", _) => frame
                    .op_stack
                    .push(Int(i32::from_ne_bytes(bytes(heap, id, offset)?))),
                ("getLong", _) => frame
                    .op_stack
                    .push(Long(i64::from_ne_bytes(bytes(heap, id, offset)?))),
                ("putInt", Some(Int(n))) => put_bytes(heap, id, offset, &n.to_ne_bytes())?,
                ("putLong", Some(Long(n))) => put_bytes(heap, id, offset, &n.to_ne_bytes())?,
                _ => return Err(invalid().into()),
            }
            return Ok(());
        }
        array_slot(heap, id, offset, op)?
    } else {
        let ty = field_type(
            space,
            heap.get_object_class_id(id as usize)? as usize,
            offset,
        )?;
        check_kind(ty, op)?;
        Slot::Field(ty)
    };
    if let (Some(expected), Some(new)) = (expected, update) {
        let bits = |value| match value {
            Int(v) => Ok(v as u32 as u64),
            Long(v) => Ok(v as u64),
            Reference(id) => Ok(id as u64),
            Null => Ok(0),
            _ => Err(invalid()),
        };
        if let (Slot::Object(_), Reference(value)) = (&slot, new) {
            check_store(id, value, heap, space)?;
        }
        let width = if op.contains("Long") { 8 } else { 4 };
        let pos = match slot {
            Slot::Field(_) => crate::runtime::heap::OBJECT_HEADER_SIZE as usize + offset as usize,
            _ => offset as usize,
        };
        let success = heap.compare_exchange(id, pos, width, bits(expected)?, bits(new)?);
        frame.op_stack.push(Int(success as i32));
        return Ok(());
    }
    let old = match slot {
        Slot::Field(ty) => read_value(heap, id, offset, ty),
        Slot::Object(i) => heap
            .get_reference_array_element(id, i)
            .map_or(Null, |v| Reference(v as u32)),
        Slot::Primitive(i) => {
            let (kind, value) = heap.get_basic_array_element(id, i);
            let value = value.ok_or_else(invalid)?;
            if kind == 10 {
                Int(value as i32)
            } else {
                Long(value as i64)
            }
        }
    };
    let Some(new) = update else {
        frame.op_stack.push(old);
        return Ok(());
    };
    match (slot, new) {
        (Slot::Field(ty), _) => write_value(heap, id, offset, ty, new)?,
        (Slot::Primitive(i), Int(v)) => heap.put_basic_array_element(id, i, v as u64),
        (Slot::Primitive(i), Long(v)) => heap.put_basic_array_element(id, i, v as u64),
        (Slot::Object(i), Null) => heap.put_reference_array_element(id, i, 0),
        (Slot::Object(i), Reference(v)) => {
            check_store(id, v, heap, space)?;
            heap.put_reference_array_element(id, i, v.into());
        }
        _ => return Err(invalid().into()),
    }
    Ok(())
}

// java.nio.Bits 通过写入 long 再读取第一个字节判断本机字节序。
// 地址是 32 位的虚拟偏移，0 表示空指针，堆外缓冲区总量单独限制为 Xmx。
pub(super) fn memory(frame: &mut StackFrame, heap: &mut Heap, op: &str) -> Result<(), Throwable> {
    let mut buffers = heap.buffers.lock().unwrap();
    if matches!(op, "getInt" | "putInt") {
        let value = if op == "putInt" {
            Some(frame.pop_int()?)
        } else {
            None
        };
        let address = frame.pop_long()?;
        frame.pop_reference()?;
        let (bytes, _) = buffer(&mut buffers, address)?
            .split_first_chunk_mut::<4>()
            .ok_or_else(invalid)?;
        if let Some(value) = value {
            *bytes = value.to_ne_bytes();
        } else {
            frame.op_stack.push(Int(i32::from_ne_bytes(*bytes)));
        }
        return Ok(());
    }
    let value = if op == "putLong" {
        Some(frame.pop_long()?.to_ne_bytes())
    } else {
        None
    };
    let arg = u32::try_from(frame.pop_long()?).map_err(|_| invalid())?;
    frame.pop_reference()?;
    match op {
        "allocateMemory" if arg == 0 => frame.op_stack.push(Long(0)),
        "allocateMemory" => {
            let limit = heap.capacity();
            let oom = || {
                crate::common::error::JvmError::out_of_memory(
                    limit as u64,
                    arg.into(),
                    "Native buffer",
                )
            };
            let used: usize = buffers.values().map(Vec::len).sum();
            if arg as usize > limit - used {
                return Err(oom().into());
            }
            let base = match buffers.last_key_value() {
                None => 8,
                Some((&start, bytes)) => (start + bytes.len() as u32)
                    .checked_next_multiple_of(8)
                    .ok_or_else(oom)?,
            };
            base.checked_add(arg).ok_or_else(oom)?;
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(arg as usize).map_err(|_| oom())?;
            bytes.resize(arg as usize, 0);
            buffers.insert(base, bytes);
            frame.op_stack.push(Long(base.into()));
        }
        "freeMemory" => {
            if arg != 0 && buffers.remove(&arg).is_none() {
                return Err(invalid().into());
            }
        }
        _ => {
            let (&base, bytes) = buffers.range_mut(..=arg).next_back().ok_or_else(invalid)?;
            let offset = (arg - base) as usize;
            if let Some(data) = value {
                bytes
                    .get_mut(offset..)
                    .and_then(|tail| tail.get_mut(..8))
                    .ok_or_else(invalid)?
                    .copy_from_slice(&data);
            } else {
                frame
                    .op_stack
                    .push(Int(*bytes.get(offset).ok_or_else(invalid)? as i8 as i32));
            }
        }
    }
    Ok(())
}

// 所有堆外地址都指向 Tomato 分配的缓冲区，不能用作宿主机指针。
pub(super) fn buffer(
    buffers: &mut std::collections::BTreeMap<u32, Vec<u8>>,
    address: i64,
) -> Result<&mut [u8], Throwable> {
    let addr = u32::try_from(address).map_err(|_| invalid())?;
    let (&base, data) = buffers.range_mut(..=addr).next_back().ok_or_else(invalid)?;
    data.get_mut((addr - base) as usize..)
        .ok_or_else(|| invalid().into())
}

pub(super) fn copy_memory(
    frame: &mut StackFrame,
    heap: &mut Heap,
    op: &str,
) -> Result<(), Throwable> {
    let fill = if op != "copyMemory" {
        Some(frame.pop_int()? as u8)
    } else {
        None
    };
    let len = if op == "putByte" {
        1
    } else {
        usize::try_from(frame.pop_long()?).map_err(|_| invalid())?
    };
    let dst = frame.pop_long()?;
    let dest = if op == "putByte" {
        Null
    } else {
        frame.pop_reference()?
    };
    let data = if let Some(byte) = fill {
        if len > heap.capacity() {
            return Err(invalid().into());
        }
        vec![byte; len]
    } else {
        let src = frame.pop_long()?;
        if let Reference(a) = frame.pop_reference()? {
            let (start, width) =
                byte_range(heap, a, u32::try_from(src).map_err(|_| invalid())?, len)?;
            if width != 1 {
                return Err(invalid().into());
            }
            (start..start + len)
                .map(|i| heap.get_basic_array_element(a, i).1.unwrap() as u8)
                .collect()
        } else {
            buffer(&mut heap.buffers.lock().unwrap(), src)?
                .get(..len)
                .ok_or_else(invalid)?
                .to_vec()
        }
    };
    frame.pop_reference()?;
    if let Reference(a) = dest {
        put_bytes(heap, a, u32::try_from(dst).map_err(|_| invalid())?, &data)
    } else {
        buffer(&mut heap.buffers.lock().unwrap(), dst)?
            .get_mut(..len)
            .ok_or_else(invalid)?
            .copy_from_slice(&data);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_array_reads_are_unaligned_and_bounded() {
        let mut heap = Heap::with_limit(128);
        let id = heap.create_basic_array(8, 9, 1).unwrap() as u32;
        for i in 0..9 {
            heap.put_basic_array_element(id, i, i as u64);
        }
        let base = ARRAY_HEADER_SIZE_BASIC;
        assert_eq!(bytes::<4>(&heap, id, base + 1).unwrap(), [1, 2, 3, 4]);
        assert_eq!(
            bytes::<8>(&heap, id, base + 1).unwrap(),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
        assert!(bytes::<4>(&heap, id, base - 1).is_err());
        assert!(bytes::<8>(&heap, id, base + 2).is_err());
        let chars = heap.create_basic_array(5, 2, 1).unwrap() as u32;
        heap.put_basic_array_element(chars, 0, 0x4e2d);
        heap.put_basic_array_element(chars, 1, 0x6587);
        let expected = [0x4e2du16.to_ne_bytes(), 0x6587u16.to_ne_bytes()].concat();
        assert_eq!(bytes::<4>(&heap, chars, base).unwrap().as_slice(), expected);
        assert!(bytes::<4>(&heap, chars, base + 1).is_err());
        put_bytes(&mut heap, chars, base + 1, &[5, 9]).unwrap();
        assert!(put_bytes(&mut heap, chars, base + 2, &[1, 2, 3, 4]).is_err());
        assert_eq!(
            bytes::<4>(&heap, chars, base).unwrap(),
            [expected[0], 5, 9, expected[3]]
        );
    }

    #[test]
    fn array_offsets_must_match_element_type_and_bounds() {
        let mut heap = Heap::with_limit(256);
        let id = heap.create_basic_array(11, 2, 1).unwrap() as u32;
        let base = ARRAY_HEADER_SIZE_BASIC;
        assert!(matches!(
            array_slot(&heap, id, base + 8, "getLongVolatile"),
            Ok(Slot::Primitive(1))
        ));
        for offset in [base - 1, base + 1, base + 16] {
            assert!(array_slot(&heap, id, offset, "getLongVolatile").is_err());
        }
        assert!(array_slot(&heap, id, base, "putObject").is_err());
        assert!(array_slot(&heap, id, base, "compareAndSwapInt").is_err());
    }

    #[test]
    fn selector_int_access_stays_in_the_allocated_buffer() {
        let mut heap = Heap::with_limit(16);
        heap.buffers.lock().unwrap().insert(8, vec![0; 12]);
        let mut frame =
            StackFrame::new(0, 4, 0, vec![], String::new(), String::new(), String::new());
        frame.op_stack = vec![Reference(1), Long(16), Int(-42)];
        memory(&mut frame, &mut heap, "putInt").unwrap();
        frame.op_stack = vec![Reference(1), Long(16)];
        memory(&mut frame, &mut heap, "getInt").unwrap();
        assert_eq!(frame.pop_int().unwrap(), -42);
        frame.op_stack = vec![Reference(1), Long(17), Int(0)];
        assert!(memory(&mut frame, &mut heap, "putInt").is_err());
        frame.op_stack = vec![Reference(1), Long(17)];
        assert!(memory(&mut frame, &mut heap, "getInt").is_err());
    }

    #[test]
    fn native_buffers_reject_overflow_and_access_after_free() {
        let mut heap = Heap::with_limit(16);
        let mut frame =
            StackFrame::new(0, 4, 0, vec![], String::new(), String::new(), String::new());
        frame.op_stack = vec![Reference(1), Long(8)];
        memory(&mut frame, &mut heap, "allocateMemory").unwrap();
        let Some(Long(base)) = frame.op_stack.pop() else {
            panic!()
        };
        frame.op_stack = vec![Reference(1), Long(9)];
        assert!(memory(&mut frame, &mut heap, "allocateMemory").is_err());
        frame.op_stack = vec![Reference(1), Long(base + 1), Long(1)];
        assert!(memory(&mut frame, &mut heap, "putLong").is_err());
        frame.op_stack = vec![Reference(1), Long(base + 8)];
        assert!(memory(&mut frame, &mut heap, "getByte").is_err());
        frame.op_stack = vec![Reference(1), Long(base)];
        memory(&mut frame, &mut heap, "freeMemory").unwrap();
        frame.op_stack = vec![Reference(1), Long(base)];
        assert!(memory(&mut frame, &mut heap, "getByte").is_err());
    }
}
