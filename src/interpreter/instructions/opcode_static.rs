use super::opcode_field::field_name_and_descriptor;
use crate::{
    classfile::class::ConstantPoolInfo,
    classloader::class_loader,
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

// Fieldref 可以指向子类，静态值必须从实际声明该字段的类读取或写入。
fn resolve_static_field(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(String, String), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let index = u16::from_be_bytes([frame.code[frame.pc + 1], frame.code[frame.pc + 2]]);
    frame.pc += 3;
    let class = &metaspace.classes[frame.class];
    let Some(ConstantPoolInfo::Fieldref(class_index, name_and_type)) =
        class.constant_pool.get(index as usize)
    else {
        return Err(
            JvmError::class_format(&frame.class_name, "Invalid field reference", None).into(),
        );
    };
    let owner = class
        .class_name_at(*class_index)
        .ok_or_else(|| JvmError::class_format(&frame.class_name, "Invalid field owner", None))?
        .clone();
    let (name, descriptor) = field_name_and_descriptor(class, *name_and_type)?;
    let (name, descriptor) = (name.clone(), descriptor.clone());

    // JVMS 5.4.3.2 依次查当前类、直接父接口（递归）、父类。只初始化声明者。
    let mut pending = vec![owner.clone()];
    let mut visited = std::collections::HashSet::new();
    while let Some(candidate) = pending.pop() {
        let class = class_loader::find_class(&candidate, vm_stack, heap, metaspace)?;
        if class.field_info.get(&name).is_some_and(|f| f.descriptor == descriptor) {
            class_loader::init_class(&candidate, vm_stack, heap, metaspace)?;
            return Ok((candidate, name));
        }
        if !visited.insert(class.id) {
            continue;
        }
        if !class.super_class_name.is_empty() && class.access_flags & 0x0200 == 0 {
            pending.push(class.super_class_name.clone());
        }
        pending.extend(class.interface_names().into_iter().rev());
    }
    Err(JvmError::NoSuchFieldError {
        class_name: owner,
        field_name: name,
        field_descriptor: Some(descriptor),
        message: "NoSuchFieldError".into(),
    }.into())
}

pub fn putstatic(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let (class_name, field_name) = resolve_static_field(vm_stack, heap, metaspace)?;
    let value = vm_stack.last_mut().unwrap().op_stack.pop().unwrap();
    metaspace.put_field_value_to_root(&class_name, &field_name, value)
}

pub fn getstatic(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let (class_name, field_name) = resolve_static_field(vm_stack, heap, metaspace)?;
    let value = metaspace.get_field_value_from_root(&class_name, &field_name)?;
    vm_stack.last_mut().unwrap().op_stack.push(value);
    Ok(())
}
