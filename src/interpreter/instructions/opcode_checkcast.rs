use super::opcode_instanceof::{matches_in, reference_name, target_index};
use crate::{
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub fn checkcast(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let index = target_index(stack, heap, space)?;
    let frame = stack.last_mut().unwrap();
    let target = space.classes[frame.class].class_name_at(index).unwrap();
    // 成功时保留原引用，null 也可转换为任意引用类型。
    match frame.op_stack.last() {
        Some(StackFrameValue::Null) => {}
        Some(StackFrameValue::Reference(id)) => {
            if !matches_in(*id, target, space.classes[frame.class].loader, heap, space)? {
                let actual = reference_name(*id, heap, space)?;
                return Err(Exception::class_cast(actual, target, "Incompatible cast").into());
            }
        }
        _ => {
            return Err(JvmError::class_format(
                &frame.class_name,
                "checkcast requires a reference",
                Some(frame.pc as u32),
            )
            .into())
        }
    }
    frame.pc += 3;
    Ok(())
}
