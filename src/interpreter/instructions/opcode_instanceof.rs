use super::opcode_array::extract_array_base_type_info;
use crate::{
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::u8c::u8s_to_u16,
};

// 只读已有的类型信息，避免 instanceof 触发目标类的静态初始化。
pub(crate) fn matches_class(id: usize, target: &str, metaspace: &Metaspace) -> bool {
    let class = &metaspace.classes[id];
    if class.class_name == target || target == "java/lang/Object" {
        return true;
    }
    for &index in &class.interfaces {
        if let Some(name) = class.class_name_at(index) {
            if name == target
                || metaspace
                    .class_map
                    .get(name)
                    .is_some_and(|&id| matches_class(id, target, metaspace))
            {
                return true;
            }
        }
    }
    !class.super_class_name.is_empty() && matches_class(class.super_class_id, target, metaspace)
}

fn matches_array(id: u32, target: &str, heap: &Heap, metaspace: &Metaspace) -> bool {
    let (component, atype, rank) = heap.get_array_info(id);
    let base = target.trim_start_matches('[');
    let target_rank = target.len() - base.len();
    if target_rank < rank as usize {
        // 比较到这一层时，实际元素仍是数组。
        let name = if target_rank == 0 {
            Some(base)
        } else {
            base.strip_prefix('L').and_then(|s| s.strip_suffix(';'))
        };
        return matches!(
            name,
            Some("java/lang/Object" | "java/lang/Cloneable" | "java/io/Serializable")
        );
    }
    if target_rank != rank as usize {
        return false;
    }
    match extract_array_base_type_info(target) {
        Some((12, Some(name))) => {
            component.is_some_and(|id| matches_class(id as usize, &name, metaspace))
        }
        Some((expected, None)) => atype == expected,
        _ => false,
    }
}

pub fn instanceof(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let index = u8s_to_u16(&frame.code[frame.pc + 1..frame.pc + 3]);
    let target = metaspace.classes[frame.class]
        .class_name_at(index)
        .ok_or_else(|| {
            JvmError::class_format(
                &frame.class_name,
                "Invalid instanceof target",
                Some(frame.pc as u32),
            )
        })?;
    let result = match frame.op_stack.pop() {
        Some(StackFrameValue::Null) => false,
        Some(StackFrameValue::Reference(id)) if heap.is_array(id as usize) => {
            matches_array(id, target, heap, metaspace)
        }
        Some(StackFrameValue::Reference(id)) => matches_class(
            heap.get_object_class_id(id as usize)? as usize,
            target,
            metaspace,
        ),
        _ => {
            return Err(JvmError::class_format(
                &frame.class_name,
                "instanceof requires a reference",
                Some(frame.pc as u32),
            )
            .into())
        }
    };
    frame.op_stack.push(StackFrameValue::Int(i32::from(result)));
    frame.pc += 3;
    Ok(())
}
