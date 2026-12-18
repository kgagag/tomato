use super::access;
use super::opcode_field::{check_field_kind, check_write, field_ref, field_value};
use crate::{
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
    write: bool,
) -> Result<(String, String, String), Throwable> {
    let frame = vm_stack.last_mut().unwrap();
    let (owner, name, descriptor) = field_ref(frame, &metaspace.classes[frame.class])?;
    let (owner, name, descriptor) = (owner.clone(), name.clone(), descriptor.clone());
    frame.pc += 3;

    // JVMS 5.4.3.2 依次查当前类、直接父接口（递归）、父类。只初始化声明者。
    let mut pending = vec![owner.clone()];
    let mut visited = std::collections::HashSet::new();
    while let Some(candidate) = pending.pop() {
        let class = class_loader::find_class(&candidate, vm_stack, heap, metaspace)?;
        let frame = vm_stack.last().unwrap();
        if candidate == owner {
            access::check_class(&frame.class_name, class)?;
        }
        if let Some(field) = class
            .field_info
            .get(&name)
            .filter(|f| f.descriptor == descriptor)
        {
            let flags = field.access_flag;
            access::check_member(frame, metaspace, &candidate, &name, flags, "field", None)?;
            check_field_kind(&candidate, &name, flags, true)?;
            if write {
                check_write(frame, metaspace, &candidate, &name, flags)?;
            }
            class_loader::init_class(&candidate, vm_stack, heap, metaspace)?;
            return Ok((candidate, name, descriptor));
        }
        if !visited.insert(class.id) {
            continue;
        }
        if !class.super_class_name.is_empty() && !class.is_interface() {
            pending.push(class.super_class_name.clone());
        }
        pending.extend(class.interface_names().into_iter().rev());
    }
    Err(JvmError::NoSuchFieldError {
        class_name: owner,
        field_name: name,
        field_descriptor: Some(descriptor),
        message: "NoSuchFieldError".into(),
    }
    .into())
}

pub fn putstatic(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let (class_name, field_name, descriptor) =
        resolve_static_field(vm_stack, heap, metaspace, true)?;
    let frame = vm_stack.last_mut().unwrap();
    let value = frame.pop_operand()?;
    let value = field_value(frame, &descriptor, value, heap, metaspace)?;
    metaspace.put_field_value_to_root(&class_name, &field_name, value)
}

pub fn getstatic(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let (class_name, field_name, descriptor) =
        resolve_static_field(vm_stack, heap, metaspace, false)?;
    let value = metaspace.get_field_value_from_root(&class_name, &field_name)?;
    let frame = vm_stack.last_mut().unwrap();
    let value = field_value(frame, &descriptor, value, heap, metaspace)?;
    frame.op_stack.push(value);
    Ok(())
}
