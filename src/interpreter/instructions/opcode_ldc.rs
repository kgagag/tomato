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
        (false, Some(Cp::Class(_))) => {
            let caller = frame.class;
            super::access::resolve_type(stack, index, heap, metaspace)?;
            let name = metaspace.classes[caller]
                .class_name_at(index)
                .unwrap()
                .clone();
            Value::Reference(java::resolved_mirror(
                metaspace.classes[caller].loader,
                &name,
                stack,
                heap,
                metaspace,
            )?)
        }
        (false, Some(Cp::String(index))) => {
            let Some(Cp::Utf8(text)) = pool.get(*index as usize) else {
                return Err(invalid());
            };
            Value::Reference(java::string_literal(text.clone(), stack, heap, metaspace)?)
        }
        _ => return Err(invalid()),
    };
    let frame = &mut stack[frame_index];
    if matches!(
        value,
        Value::Int(_) | Value::Float(_) | Value::Long(_) | Value::Double(_)
    ) {
        frame.last_numeric_ldc = Some((frame.pc, value));
    }
    frame.op_stack.push(value);
    frame.pc += width;
    Ok(())
}
