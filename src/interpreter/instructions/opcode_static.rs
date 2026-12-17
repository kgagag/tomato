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

    class_loader::find_class(&owner, vm_stack, heap, metaspace)?;
    let (_, _, _, _, declaring_class) = metaspace.get_field_tupple(&owner, &name, &descriptor)?;
    class_loader::init_class(&declaring_class, vm_stack, heap, metaspace)?;
    Ok((declaring_class, name))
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
