use super::access;
use super::opcode_field::{check_field_kind, check_write, field_value, lookup_field};
use crate::classfile::class::StaticField;
use crate::{
    classloader::class_loader,
    common::{error::Throwable, stack_frame::StackFrame},
    runtime::{heap::Heap, metaspace::Metaspace},
};

// Fieldref 可以指向子类，静态值必须从实际声明该字段的类读取或写入。
fn resolve_static_field(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
    write: bool,
) -> Result<usize, Throwable> {
    let frame = vm_stack.last().unwrap();
    let caller = frame.class;
    let Some(&[_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated field instruction"));
    };
    let index = u16::from_be_bytes([hi, lo]) as usize;
    if metaspace
        .classes
        .cache(caller)
        .static_fields
        .get(index)
        .is_none()
    {
        let (_, id, name) = lookup_field(vm_stack, heap, metaspace)?;
        let frame = vm_stack.last().unwrap();
        let class = &metaspace.classes[id];
        let field = &class.field_info[&name];
        let flags = field.access_flag;
        access::check_member(frame, metaspace, id, &name, flags, "field", None)?;
        check_field_kind(&class.class_name, &name, flags, true)?;
        let resolved = StaticField {
            declaring: id,
            name,
            descriptor: field.descriptor.clone(),
            access_flag: flags,
            value: field.value.clone(),
        };
        metaspace
            .classes
            .cache_mut(caller)
            .static_fields
            .insert(index, resolved);
    }
    let frame = vm_stack.last_mut().unwrap();
    frame.pc += 3;
    let field = metaspace
        .classes
        .cache(caller)
        .static_fields
        .get(index)
        .unwrap();
    let id = field.declaring;
    if write {
        check_write(frame, metaspace, id, &field.name, field.access_flag)?;
    }
    if !metaspace.classes[id].init.initialized() {
        class_loader::init_class_id(id, vm_stack, heap, metaspace)?;
    }
    Ok(index)
}

pub fn putstatic(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let index = resolve_static_field(vm_stack, heap, metaspace, true)?;
    let frame = vm_stack.last_mut().unwrap();
    let field = metaspace
        .classes
        .cache(frame.class)
        .static_fields
        .get(index)
        .unwrap();
    let value = frame.pop_operand()?;
    let value = field_value(frame, &field.descriptor, value, heap, metaspace)?;
    heap.store_static(&mut field.value.lock().unwrap(), value);
    Ok(())
}

pub fn getstatic(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let index = resolve_static_field(vm_stack, heap, metaspace, false)?;
    let frame = vm_stack.last_mut().unwrap();
    let field = metaspace
        .classes
        .cache(frame.class)
        .static_fields
        .get(index)
        .unwrap();
    let value = field.value.read(&field.descriptor);
    let value = field_value(frame, &field.descriptor, value, heap, metaspace)?;
    frame.op_stack.push(value);
    Ok(())
}
