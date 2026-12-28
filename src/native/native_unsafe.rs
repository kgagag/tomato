use super::native_access::{class_name, member};
use crate::{
    classfile::class::{FieldAccessFlag, FieldInfo},
    common::{
        error::{Exception, Throwable},
        param::DataType,
        stack_frame::StackFrame,
        value::StackFrameValue::{self, Double, Float, Int, Long, Null, Reference},
    },
    interpreter::instructions::{
        opcode_field::{read_value, write_value},
        opcode_instanceof::check_store,
    },
    runtime::{
        heap::{Heap, ARRAY_HEADER_SIZE},
        metaspace::Metaspace,
    },
};

// 静态字段以声明类的 Class 为基址。高位区分静态字段表序号和 Class 自身的实例字段偏移。
const STATIC: u32 = 1 << 31;

fn invalid() -> Exception {
    Exception::IllegalArgumentException("Invalid Unsafe type or offset".into())
}

pub(super) fn field_layout(
    arg: u32,
    heap: &Heap,
    space: &Metaspace,
    is_static: bool,
) -> Result<(usize, u32), Throwable> {
    let (owner, slot) = member(arg, heap, space)?;
    let field = space.classes[owner]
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
    Ok((owner, offset))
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
        let (_, offset) = field_layout(arg, heap, space, op == "staticFieldOffset")?;
        frame.op_stack.push(Long(offset.into()));
        return Ok(());
    }
    let (base, scale) = match class_name(arg, heap, space)?.as_str() {
        "[Z" | "[B" => (ARRAY_HEADER_SIZE, 1),
        "[S" | "[C" => (ARRAY_HEADER_SIZE, 2),
        "[I" | "[F" => (ARRAY_HEADER_SIZE, 4),
        "[J" | "[D" => (ARRAY_HEADER_SIZE, 8),
        name if name.starts_with("[L") || name.starts_with("[[") => (ARRAY_HEADER_SIZE, 4),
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
pub(crate) fn field_at_offset(
    space: &Metaspace,
    class_id: usize,
    offset: u32,
) -> Result<&FieldInfo, Throwable> {
    let mut class = &space.classes[class_id];
    loop {
        if let Some(field) = class
            .field_info
            .values()
            .find(|f| f.offset == offset && !FieldAccessFlag::Static.is_set(f.access_flag))
        {
            return Ok(field);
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
    Field(&'a FieldInfo),
    Primitive(usize),
    Object(usize),
}

// 数组偏移必须落在对应类型的元素起点，禁止越界和跨类型访问。
fn array_slot(heap: &Heap, id: u32, offset: u64, op: &str) -> Option<Slot<'static>> {
    let (_, kind, depth) = heap.get_array_info(id);
    let (base, scale) = match (kind, depth) {
        (4, 1) if op.contains("Boolean") => (ARRAY_HEADER_SIZE, 1),
        (5, 1) if op.contains("Char") => (ARRAY_HEADER_SIZE, 2),
        (6, 1) if op.contains("Float") => (ARRAY_HEADER_SIZE, 4),
        (7, 1) if op.contains("Double") => (ARRAY_HEADER_SIZE, 8),
        (8, 1) if op.contains("Byte") => (ARRAY_HEADER_SIZE, 1),
        (9, 1) if op.contains("Short") => (ARRAY_HEADER_SIZE, 2),
        (10, 1) if op.contains("Int") => (ARRAY_HEADER_SIZE, 4),
        (11, 1) if op.contains("Long") => (ARRAY_HEADER_SIZE, 8),
        _ if (kind == 12 || depth > 1) && op.contains("Object") => (ARRAY_HEADER_SIZE, 4),
        _ => return None,
    };
    let bytes = offset.checked_sub(u64::from(base))?;
    if bytes % scale != 0 || bytes / scale >= u64::from(heap.get_array_length(id)) {
        return None;
    }
    let index = (bytes / scale) as usize;
    Some(if kind != 12 && depth == 1 {
        Slot::Primitive(index)
    } else {
        Slot::Object(index)
    })
}

// 机器码只处理引用数组。非数组、非法偏移和错误类型交回原 Native 指令。
pub(crate) fn read_array_reference(heap: &Heap, id: u32, offset: u64) -> Option<u64> {
    if id == 0 || !heap.is_array(id as usize) {
        return None;
    }
    let Slot::Object(index) = array_slot(heap, id, offset, "getObject")? else {
        return None;
    };
    Some(heap.get_reference_array_element(id, index).unwrap_or(0))
}

// 按字节访问前检查整个区间，禁止碰到对象头、引用槽或相邻对象。
fn byte_range(heap: &Heap, id: u32, offset: u64, len: usize) -> Result<(usize, usize), Throwable> {
    if !heap.is_array(id as usize) {
        return Err(invalid().into());
    }
    let start = usize::try_from(
        offset
            .checked_sub(u64::from(ARRAY_HEADER_SIZE))
            .ok_or_else(invalid)?,
    )
    .map_err(|_| invalid())?;
    let width = match heap.get_array_info(id) {
        (None, 4 | 8, 1) => 1,
        (None, 5 | 9, 1) => 2,
        (None, 6 | 10, 1) => 4,
        (None, 7 | 11, 1) => 8,
        _ => return Err(invalid().into()),
    };
    if start.checked_add(len).ok_or_else(invalid)? > heap.get_array_length(id) as usize * width {
        return Err(invalid().into());
    }
    Ok((start, width))
}

fn put_bytes(heap: &Heap, id: u32, offset: u64, data: &[u8]) -> Result<(), Throwable> {
    let (start, width) = byte_range(heap, id, offset, data.len())?;
    let first = if cfg!(target_endian = "little") {
        0
    } else {
        8 - width
    };
    let mut written = 0;
    while written < data.len() {
        let pos = start + written;
        let index = pos / width;
        let from = pos % width;
        let count = (width - from).min(data.len() - written);
        let mut unit = if count == width {
            [0; 8]
        } else {
            heap.get_basic_array_element(id, index)
                .1
                .unwrap()
                .to_ne_bytes()
        };
        unit[first + from..first + from + count].copy_from_slice(&data[written..written + count]);
        heap.put_basic_array_element(id, index, u64::from_ne_bytes(unit));
        written += count;
    }
    Ok(())
}

fn read_bytes(heap: &Heap, id: u32, offset: u64, data: &mut [u8]) -> Result<(), Throwable> {
    let (start, width) = byte_range(heap, id, offset, data.len())?;
    let first = if cfg!(target_endian = "little") {
        0
    } else {
        8 - width
    };
    let mut read = 0;
    while read < data.len() {
        let pos = start + read;
        let from = pos % width;
        let count = (width - from).min(data.len() - read);
        let unit = heap
            .get_basic_array_element(id, pos / width)
            .1
            .unwrap()
            .to_ne_bytes();
        data[read..read + count].copy_from_slice(&unit[first + from..first + from + count]);
        read += count;
    }
    Ok(())
}

// 普通读写允许把一维基本类型数组当作连续字节。null 基址对应 VM 的堆外缓冲区。
fn bytes<const N: usize>(heap: &Heap, id: Option<u32>, offset: u64) -> Result<[u8; N], Throwable> {
    let mut data = [0; N];
    if let Some(id) = id {
        read_bytes(heap, id, offset, &mut data)?;
    } else {
        let mut buffers = heap.buffers.lock().unwrap();
        let src = buffer(&mut buffers, offset as i64)?;
        data.copy_from_slice(src.get(..N).ok_or_else(invalid)?);
    }
    Ok(data)
}

fn raw_access(
    frame: &mut StackFrame,
    heap: &Heap,
    id: Option<u32>,
    offset: u64,
    op: &str,
    value: Option<StackFrameValue>,
) -> Result<(), Throwable> {
    let write = |data: &[u8]| {
        if let Some(id) = id {
            put_bytes(heap, id, offset, data)
        } else {
            let mut buffers = heap.buffers.lock().unwrap();
            let dst = buffer(&mut buffers, offset as i64)?;
            dst.get_mut(..data.len())
                .ok_or_else(invalid)?
                .copy_from_slice(data);
            Ok(())
        }
    };
    let result = match (op, value) {
        ("getByte", _) => Int(i8::from_ne_bytes(bytes(heap, id, offset)?) as i32),
        ("getBoolean", _) => Int((bytes::<1>(heap, id, offset)?[0] != 0) as i32),
        ("getShort", _) => Int(i16::from_ne_bytes(bytes(heap, id, offset)?) as i32),
        ("getChar", _) => Int(u16::from_ne_bytes(bytes(heap, id, offset)?) as i32),
        ("getInt", _) => Int(i32::from_ne_bytes(bytes(heap, id, offset)?)),
        ("getLong", _) => Long(i64::from_ne_bytes(bytes(heap, id, offset)?)),
        ("getFloat", _) => Float(f32::from_ne_bytes(bytes(heap, id, offset)?)),
        ("getDouble", _) => Double(f64::from_ne_bytes(bytes(heap, id, offset)?)),
        ("getAddress", _) => Long(u32::from_ne_bytes(bytes(heap, id, offset)?).into()),
        ("putByte", Some(Int(n))) => return write(&[n as u8]),
        ("putBoolean", Some(Int(n))) => return write(&[(n & 1) as u8]),
        ("putShort" | "putChar", Some(Int(n))) => return write(&(n as u16).to_ne_bytes()),
        ("putInt", Some(Int(n))) => return write(&n.to_ne_bytes()),
        ("putLong", Some(Long(n))) => return write(&n.to_ne_bytes()),
        ("putFloat", Some(Float(n))) => return write(&n.to_ne_bytes()),
        ("putDouble", Some(Double(n))) => return write(&n.to_ne_bytes()),
        ("putAddress", Some(Long(n))) => {
            return write(&u32::try_from(n).map_err(|_| invalid())?.to_ne_bytes())
        }
        _ => return Err(invalid().into()),
    };
    frame.op_stack.push(result);
    Ok(())
}

fn operand(frame: &mut StackFrame, op: &str) -> Result<StackFrameValue, Throwable> {
    if op.contains("Object") {
        frame.pop_reference()
    } else if op.contains("Long") || op == "putAddress" {
        frame.pop_long().map(Long)
    } else if op.contains("Float") {
        frame.pop_float().map(Float)
    } else if op.contains("Double") {
        frame.pop_double().map(Double)
    } else {
        frame.pop_int().map(Int)
    }
}

// 实例和数组的 CAS 必须与解释器和 JIT 使用同一个原子字。
pub(super) fn atomic(
    frame: &mut StackFrame,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let cas = op.starts_with("compareAndSwap");
    let update = (cas || op.starts_with("put"))
        .then(|| operand(frame, op))
        .transpose()?;
    let expected = cas.then(|| operand(frame, op)).transpose()?;
    let offset = u64::try_from(frame.pop_long()?).map_err(|_| invalid())?;
    let target = frame.pop_reference()?;
    frame.pop_reference()?;
    let Reference(id) = target else {
        if cas || op.contains("Object") || op.contains("Volatile") || op.contains("Ordered") {
            return Err(Exception::null_pointer("Unsafe receiver").into());
        }
        return raw_access(frame, heap, None, offset, op, update);
    };

    // 数组基址不会和 Class 镜像混淆，位 31 也是合法的数组字节偏移。
    if !heap.is_array(id as usize) && offset & u64::from(STATIC) != 0 {
        let offset = u32::try_from(offset).map_err(|_| invalid())?;
        if space.classes[heap.get_object_class_id(id as usize)? as usize].class_name
            != "java/lang/Class"
        {
            return Err(invalid().into());
        }
        let index = space.mirror_class(id, heap).ok_or_else(invalid)?;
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
            let new = value
                .narrow_int(field.descriptor.as_bytes()[0])
                .unwrap_or(value);
            heap.store_static(&mut current, new);
        } else {
            frame.op_stack.push(*current);
        }
        return Ok(());
    }

    // 同类型访问使用单次原子读写。仅普通读写允许跨元素，引用槽始终走类型检查。
    if !cas
        && !op.contains("Volatile")
        && !op.contains("Ordered")
        && !op.contains("Object")
        && heap.is_array(id as usize)
        && array_slot(heap, id, offset, op).is_none()
    {
        return raw_access(frame, heap, Some(id), offset, op, update);
    }
    if let Some(value) = update {
        if let Some(success) = atomic_write(heap, space, id, offset, op, expected, value)? {
            frame.op_stack.push(Int(success as i32));
        }
        return Ok(());
    }
    let slot = checked_slot(heap, space, id, offset, op)?;
    let old = match slot {
        Slot::Field(field) => read_value(heap, id, field.offset, &field.data_type),
        Slot::Object(i) => heap
            .get_reference_array_element(id, i)
            .map_or(Null, |v| Reference(v as u32)),
        Slot::Primitive(i) => {
            let (kind, value) = heap.get_basic_array_element(id, i);
            let value = value.ok_or_else(invalid)?;
            match kind {
                4 => Int((value & 1) as i32),
                5 => Int(value as u16 as i32),
                6 => Float(f32::from_bits(value as u32)),
                7 => Double(f64::from_bits(value)),
                8 => Int(value as i8 as i32),
                9 => Int(value as i16 as i32),
                10 => Int(value as i32),
                11 => Long(value as i64),
                _ => return Err(invalid().into()),
            }
        }
    };
    frame.op_stack.push(old);
    Ok(())
}

fn checked_slot<'a>(
    heap: &Heap,
    space: &'a Metaspace,
    id: u32,
    offset: u64,
    op: &str,
) -> Result<Slot<'a>, Throwable> {
    if heap.is_array(id as usize) {
        array_slot(heap, id, offset, op).ok_or_else(|| invalid().into())
    } else {
        let field = field_at_offset(
            space,
            heap.get_object_class_id(id as usize)? as usize,
            u32::try_from(offset).map_err(|_| invalid())?,
        )?;
        check_kind(&field.data_type, op)?;
        Ok(Slot::Field(field))
    }
}

// 解释器和机器码共享偏移、类型和数组存储检查。仅 CAS 返回是否交换成功。
pub(crate) fn atomic_write(
    heap: &mut Heap,
    space: &Metaspace,
    id: u32,
    offset: u64,
    op: &str,
    expected: Option<StackFrameValue>,
    new: StackFrameValue,
) -> Result<Option<bool>, Throwable> {
    if id == 0 || (!heap.is_array(id as usize) && offset & u64::from(STATIC) != 0) {
        return Err(invalid().into());
    }
    let slot = checked_slot(heap, space, id, offset, op)?;
    // Java 8 的反射写也会走 Unsafe。构造后成功修改 final 字段须再次冻结。
    let freeze =
        matches!(slot, Slot::Field(field) if FieldAccessFlag::Final.is_set(field.access_flag));
    let result = if let Some(expected) = expected {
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
        if let Reference(old) = expected {
            heap.protect(old);
        }
        if let Reference(value) = new {
            heap.protect(value);
        }
        if !heap.compare_exchange(id, pos, width, bits(expected)?, bits(new)?) {
            return Ok(Some(false));
        }
        Some(true)
    } else {
        match (slot, new) {
            (Slot::Field(field), _) => write_value(heap, id, field.offset, &field.data_type, new)?,
            (Slot::Primitive(i), Int(v)) => {
                let n = if op.contains("Boolean") { v & 1 } else { v };
                heap.put_basic_array_element(id, i, n as u64)
            }
            (Slot::Primitive(i), Float(v)) => {
                heap.put_basic_array_element(id, i, v.to_bits().into())
            }
            (Slot::Primitive(i), Double(v)) => heap.put_basic_array_element(id, i, v.to_bits()),
            (Slot::Primitive(i), Long(v)) => heap.put_basic_array_element(id, i, v as u64),
            (Slot::Object(i), Null) => heap.put_reference_array_element(id, i, 0),
            (Slot::Object(i), Reference(v)) => {
                check_store(id, v, heap, space)?;
                heap.put_reference_array_element(id, i, v.into());
            }
            _ => return Err(invalid().into()),
        }
        None
    };
    if freeze {
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
    }
    Ok(result)
}

pub(super) fn load_average(frame: &mut StackFrame, heap: &Heap) -> Result<(), Throwable> {
    let count = frame.pop_int()?;
    let Reference(id) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("getLoadAverage").into());
    };
    frame.pop_reference()?;
    if !(0..=3).contains(&count)
        || !heap.is_array(id as usize)
        || heap.get_array_info(id) != (None, 7, 1)
        || count as u32 > heap.get_array_length(id)
    {
        return Err(invalid().into());
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let result = {
        let mut samples = [0.0; 3];
        // SAFETY: count 已限制为 0..=3，宿主只写入局部数组，不接触 Java 堆。
        let n = unsafe { libc::getloadavg(samples.as_mut_ptr(), count) };
        for (i, sample) in samples.iter().take(n.max(0) as usize).enumerate() {
            heap.put_basic_array_element(id, i, sample.to_bits());
        }
        n
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let result = -1;
    frame.op_stack.push(Int(result));
    Ok(())
}

// 地址是 32 位虚拟偏移。扩容成功后才移除旧块，失败时原地址和数据仍然有效。
pub(super) fn memory(frame: &mut StackFrame, heap: &mut Heap, op: &str) -> Result<(), Throwable> {
    let value = op
        .starts_with("put")
        .then(|| operand(frame, op))
        .transpose()?;
    let arg = u32::try_from(frame.pop_long()?).map_err(|_| invalid())?;
    let base = match op {
        "reallocateMemory" => u32::try_from(frame.pop_long()?).map_err(|_| invalid())?,
        "freeMemory" => arg,
        _ => 0,
    };
    frame.pop_reference()?;
    if !matches!(op, "allocateMemory" | "reallocateMemory" | "freeMemory") {
        return raw_access(frame, heap, None, arg.into(), op, value);
    }

    let mut buffers = heap.buffers.lock().unwrap();
    if op == "freeMemory" || arg == 0 {
        if base != 0 && buffers.remove(&base).is_none() {
            return Err(invalid().into());
        }
        if op != "freeMemory" {
            frame.op_stack.push(Long(0));
        }
        return Ok(());
    }
    let size = arg as usize;
    let old_len = if base == 0 {
        0
    } else {
        buffers.get(&base).ok_or_else(invalid)?.len()
    };
    if size <= old_len {
        let block = buffers.get_mut(&base).unwrap();
        block.truncate(size);
        block.shrink_to_fit();
        frame.op_stack.push(Long(base.into()));
        return Ok(());
    }
    let limit = heap.capacity();
    let oom =
        || crate::common::error::JvmError::out_of_memory(limit as u64, arg.into(), "Native buffer");
    let used: usize = buffers.values().map(Vec::len).sum();
    if size - old_len > limit - used {
        return Err(oom().into());
    }
    let address = match buffers.last_key_value() {
        None => 8,
        Some((&start, _)) if start == base => base,
        Some((&start, bytes)) => (start + bytes.len() as u32)
            .checked_next_multiple_of(8)
            .ok_or_else(oom)?,
    };
    address.checked_add(arg).ok_or_else(oom)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| oom())?;
    if let Some(previous) = buffers.remove(&base) {
        bytes.extend_from_slice(&previous);
    }
    bytes.resize(size, 0);
    buffers.insert(address, bytes);
    frame.op_stack.push(Long(address.into()));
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
    let fill = if op == "setMemory" {
        Some(frame.pop_int()? as u8)
    } else {
        None
    };
    let len = usize::try_from(frame.pop_long()?).map_err(|_| invalid())?;
    let dst = frame.pop_long()?;
    let dest = frame.pop_reference()?;
    let source = if fill.is_none() {
        let src = frame.pop_long()?;
        Some((frame.pop_reference()?, src))
    } else {
        None
    };
    frame.pop_reference()?;
    if len == 0 {
        return Ok(());
    }
    if len > heap.capacity() {
        return Err(invalid().into());
    }
    // 在申请临时空间前先校验范围。堆外填充可以直接写入，不用再分配一份缓冲区。
    if let Reference(id) = dest {
        byte_range(heap, id, u64::try_from(dst).map_err(|_| invalid())?, len)?;
    } else {
        let mut buffers = heap.buffers.lock().unwrap();
        let target = buffer(&mut buffers, dst)?
            .get_mut(..len)
            .ok_or_else(invalid)?;
        if let Some(byte) = fill {
            target.fill(byte);
            return Ok(());
        }
    }
    // 先读后写，允许源和目标重叠。
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|_| {
        crate::common::error::JvmError::out_of_memory(
            heap.capacity() as u64,
            len as u64,
            "Unsafe copy",
        )
    })?;
    match source {
        Some((Reference(id), src)) => {
            let offset = u64::try_from(src).map_err(|_| invalid())?;
            byte_range(heap, id, offset, len)?;
            data.resize(len, 0);
            read_bytes(heap, id, offset, &mut data)?;
        }
        Some((Null, src)) => data.extend_from_slice(
            buffer(&mut heap.buffers.lock().unwrap(), src)?
                .get(..len)
                .ok_or_else(invalid)?,
        ),
        None => data.resize(len, fill.unwrap()),
        _ => return Err(invalid().into()),
    }
    if let Reference(a) = dest {
        put_bytes(heap, a, u64::try_from(dst).map_err(|_| invalid())?, &data)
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
        let base = u64::from(ARRAY_HEADER_SIZE);
        assert_eq!(bytes::<4>(&heap, Some(id), base + 1).unwrap(), [1, 2, 3, 4]);
        assert_eq!(
            bytes::<8>(&heap, Some(id), base + 1).unwrap(),
            [1, 2, 3, 4, 5, 6, 7, 8]
        );
        assert!(bytes::<4>(&heap, Some(id), base - 1).is_err());
        assert!(bytes::<8>(&heap, Some(id), base + 2).is_err());
        let chars = heap.create_basic_array(5, 2, 1).unwrap() as u32;
        heap.put_basic_array_element(chars, 0, 0x4e2d);
        heap.put_basic_array_element(chars, 1, 0x6587);
        let expected = [0x4e2du16.to_ne_bytes(), 0x6587u16.to_ne_bytes()].concat();
        assert_eq!(
            bytes::<4>(&heap, Some(chars), base).unwrap().as_slice(),
            expected
        );
        assert!(bytes::<4>(&heap, Some(chars), base + 1).is_err());
        put_bytes(&heap, chars, base + 1, &[5, 9]).unwrap();
        assert!(put_bytes(&heap, chars, base + 2, &[1, 2, 3, 4]).is_err());
        assert_eq!(
            bytes::<4>(&heap, Some(chars), base).unwrap(),
            [expected[0], 5, 9, expected[3]]
        );
    }

    #[test]
    fn compiled_reference_read_distinguishes_null_from_invalid_access() {
        let mut heap = Heap::with_limit(256);
        let id = heap.create_reference_array(0, 2, 1, 12).unwrap() as u32;
        let bytes = heap.create_basic_array(8, 16, 1).unwrap() as u32;
        let base = u64::from(ARRAY_HEADER_SIZE);
        heap.put_reference_array_element(id, 1, bytes.into());
        assert_eq!(read_array_reference(&heap, id, base), Some(0));
        assert_eq!(
            read_array_reference(&heap, id, base + 4),
            Some(bytes.into())
        );
        for offset in [
            base - 1,
            base + 1,
            base + 8,
            u64::MAX,
            base | u64::from(STATIC),
        ] {
            assert_eq!(read_array_reference(&heap, id, offset), None);
        }
        assert_eq!(read_array_reference(&heap, 0, base), None);
        assert_eq!(read_array_reference(&heap, bytes, base), None);
    }

    #[test]
    fn array_offsets_must_match_element_type_and_bounds() {
        let mut heap = Heap::with_limit(256);
        let id = heap.create_basic_array(11, 2, 1).unwrap() as u32;
        let base = u64::from(ARRAY_HEADER_SIZE);
        assert!(matches!(
            array_slot(&heap, id, base + 8, "getLongVolatile"),
            Some(Slot::Primitive(1))
        ));
        for offset in [base - 1, base + 1, base + 16] {
            assert!(array_slot(&heap, id, offset, "getLongVolatile").is_none());
        }
        assert!(array_slot(&heap, id, base, "putObject").is_none());
        assert!(array_slot(&heap, id, base, "compareAndSwapInt").is_none());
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
    fn rejected_copy_preserves_target_and_reference_slots() {
        let mut heap = Heap::with_limit(256);
        let dst = heap.create_basic_array(10, 1, 1).unwrap() as u32;
        let refs = heap.create_reference_array(0, 1, 1, 12).unwrap() as u32;
        let base = i64::from(ARRAY_HEADER_SIZE);
        let reference_base = i64::from(ARRAY_HEADER_SIZE);
        heap.put_basic_array_element(dst, 0, 1234);
        heap.put_reference_array_element(refs, 0, dst.into());
        let mut frame =
            StackFrame::new(0, 8, 0, vec![], String::new(), String::new(), String::new());
        for (src, from, target, to) in [
            (dst, base + 1, dst, base),
            (dst, base, dst, base + 1),
            (refs, reference_base, dst, base),
            (dst, base, refs, reference_base),
        ] {
            frame.op_stack = vec![
                Reference(1),
                Reference(src),
                Long(from),
                Reference(target),
                Long(to),
                Long(4),
            ];
            assert!(copy_memory(&mut frame, &mut heap, "copyMemory").is_err());
            assert_eq!(heap.get_basic_array_element(dst, 0).1, Some(1234));
            assert_eq!(heap.get_reference_array_element(refs, 0), Some(dst.into()));
        }
    }

    #[test]
    fn failed_reallocation_preserves_the_original_block() {
        let mut heap = Heap::with_limit(16);
        let mut frame =
            StackFrame::new(0, 4, 0, vec![], String::new(), String::new(), String::new());
        frame.op_stack = vec![Reference(1), Long(0), Long(8)];
        memory(&mut frame, &mut heap, "reallocateMemory").unwrap();
        let base = frame.pop_long().unwrap();
        frame.op_stack = vec![Reference(1), Long(base), Long(-42)];
        memory(&mut frame, &mut heap, "putLong").unwrap();
        frame.op_stack = vec![Reference(1), Long(base), Long(17)];
        assert!(memory(&mut frame, &mut heap, "reallocateMemory").is_err());
        frame.op_stack = vec![Reference(1), Long(base)];
        memory(&mut frame, &mut heap, "getLong").unwrap();
        assert_eq!(frame.pop_long().unwrap(), -42);
        frame.op_stack = vec![Reference(1), Long(base), Long(16)];
        memory(&mut frame, &mut heap, "reallocateMemory").unwrap();
        assert_eq!(
            heap.buffers.lock().unwrap().values().next().unwrap().len(),
            16
        );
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
