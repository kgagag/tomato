use crate::{
    classfile::class::ConstantPoolInfo as Cp,
    common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue as Value},
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

// 循环回到同一条 ldc 时，数字常量可从当前栈帧直接压栈。对象仍走 VM。
pub(super) fn cached_ldc(frame: &mut StackFrame) -> bool {
    let Some((pc, value)) = frame.last_numeric_ldc else {
        return false;
    };
    if frame.pc != pc {
        return false;
    }
    frame.op_stack.push(value);
    frame.pc += if frame.code[pc] == 0x12 { 2 } else { 3 };
    true
}

pub fn ldc(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = stack.len() - 1;
    let frame = &stack[frame_index];
    let (index, width, wide_value) = match frame.code.get(frame.pc..) {
        Some(&[0x12, index, ..]) => (u16::from(index), 2, false),
        Some(&[op @ (0x13 | 0x14), hi, lo, ..]) => (u16::from_be_bytes([hi, lo]), 3, op == 0x14),
        _ => return Err(frame.verify_error("Truncated ldc")),
    };
    let pool = &metaspace.classes[frame.class].constant_pool;
    let invalid = || frame.verify_error("Invalid ldc constant");
    if index == 0 {
        return Err(invalid());
    }
    let value = match (wide_value, pool.get(index as usize)) {
        (true, Some(Cp::Long(n))) => Value::Long(*n),
        (true, Some(Cp::Double(n))) => Value::Double(*n),
        (false, Some(Cp::Float(n))) => Value::Float(*n),
        (false, Some(Cp::Integer(n))) => Value::Int(*n),
        (false, Some(Cp::Class(index))) => {
            let Some(Cp::Utf8(name)) = pool.get(*index as usize) else {
                return Err(invalid());
            };
            Value::Reference(java::create_class_object(
                &name.clone(),
                stack,
                heap,
                metaspace,
            )?)
        }
        (false, Some(Cp::String(index))) => {
            let Some(Cp::Utf8(text)) = pool.get(*index as usize) else {
                return Err(invalid());
            };
            let units = text.encode_utf16().collect::<Vec<_>>();
            let id = match heap.get_constant_string_pool(&units) {
                Some(id) => id,
                None => {
                    let id = java::create_string_object(text.clone(), stack, heap, metaspace)?;
                    heap.intern_string(units, id)
                }
            };
            // 即使先由 String.intern() 驻留，ldc 解析出的字面量也跟随类存活。
            heap.roots.literals.insert(id);
            Value::Reference(id)
        }
        _ => return Err(invalid()),
    };
    let frame = &mut stack[frame_index];
    if matches!(value, Value::Int(_) | Value::Float(_) | Value::Long(_) | Value::Double(_)) {
        frame.last_numeric_ldc = Some((frame.pc, value));
    }
    frame.op_stack.push(value);
    frame.pc += width;
    Ok(())
}
