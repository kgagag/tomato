use super::access;
use super::opcode_field::{check_field_kind, check_write, field_value, lookup_field};
use crate::{
    classloader::class_loader,
    common::{error::Throwable, stack_frame::StackFrame},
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
    let (id, name) = match metaspace.classes.cache(caller).static_fields.get(&index) {
        Some((id, name)) => (*id, Arc::clone(name)),
        None => {
            let (_, id, name) = lookup_field(vm_stack, heap, metaspace)?;
            let frame = vm_stack.last().unwrap();
            let class = &metaspace.classes[id];
            let flags = class.field_info[&name].access_flag;
            access::check_member(
                frame,
                metaspace,
                &class.class_name,
                &name,
                flags,
                "field",
                None,
            )?;
            check_field_kind(&class.class_name, &name, flags, true)?;
            let name: Arc<str> = name.into();
            metaspace
                .classes
                .cache_mut(caller)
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
    if !class.init.initialized() {
        let declaring = class.class_name.clone();
        class_loader::init_class(&declaring, vm_stack, heap, metaspace)?;
    }
    Ok((id, name))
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
    *metaspace.classes[id].field_info[name.as_ref()]
        .value
        .lock()
        .unwrap() = value;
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
    let value = *field.value.lock().unwrap();
    let value = field_value(frame, &field.descriptor, value, heap, metaspace)?;
    frame.op_stack.push(value);
    Ok(())
}
