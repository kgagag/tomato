use super::access;
use super::opcode_field::{check_field_kind, check_write, field_ref, field_value};
use crate::{
    classfile::class::InitState,
    classloader::class_loader,
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};
use std::sync::Arc;

// Fieldref 可以指向子类，静态值必须从实际声明该字段的类读取或写入。
fn resolve_static_field(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
    write: bool,
) -> Result<(usize, Arc<str>), Throwable> {
    let frame = vm_stack.last().unwrap();
    let caller = frame.class;
    let Some(&[_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated field instruction"));
    };
    let index = u16::from_be_bytes([hi, lo]);
    let (id, name) = match metaspace.classes[caller].static_fields.get(&index) {
        Some((id, name)) => (*id, Arc::clone(name)),
        None => {
            let (id, name) = lookup_static_field(vm_stack, heap, metaspace)?;
            metaspace.classes[caller]
                .static_fields
                .insert(index, (id, Arc::clone(&name)));
            (id, name)
        }
    };
    let frame = vm_stack.last_mut().unwrap();
    frame.pc += 3;
    let class = &metaspace.classes[id];
    // 同一个 Fieldref 可被读写指令共用，final 字段每次写入都要检查当前方法。
    if write {
        let field = &class.field_info[name.as_ref()];
        check_write(
            frame,
            metaspace,
            &class.class_name,
            &name,
            field.access_flag,
        )?;
    }
    if class.init_state != InitState::Initialized {
        let declaring = class.class_name.clone();
        class_loader::init_class(&declaring, vm_stack, heap, metaspace)?;
    }
    Ok((id, name))
}

fn lookup_static_field(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(usize, Arc<str>), Throwable> {
    let frame = vm_stack.last().unwrap();
    let (owner, name, descriptor) = field_ref(frame, &metaspace.classes[frame.class])?;
    let (owner, name, descriptor) = (owner.clone(), name.clone(), descriptor.clone());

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
            let id = class.id;
            let flags = field.access_flag;
            access::check_member(frame, metaspace, &candidate, &name, flags, "field", None)?;
            check_field_kind(&candidate, &name, flags, true)?;
            return Ok((id, name.into()));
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
    let (id, name) = resolve_static_field(vm_stack, heap, metaspace, true)?;
    let frame = vm_stack.last_mut().unwrap();
    let value = frame.pop_operand()?;
    let class = &metaspace.classes[id];
    let value = field_value(
        frame,
        &class.field_info[name.as_ref()].descriptor,
        value,
        heap,
        metaspace,
    )?;
    metaspace.classes[id].field_info[name.as_ref()].value = value;
    Ok(())
}

pub fn getstatic(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let (id, name) = resolve_static_field(vm_stack, heap, metaspace, false)?;
    let field = &metaspace.classes[id].field_info[name.as_ref()];
    let frame = vm_stack.last_mut().unwrap();
    let value = field_value(frame, &field.descriptor, field.value, heap, metaspace)?;
    frame.op_stack.push(value);
    Ok(())
}
