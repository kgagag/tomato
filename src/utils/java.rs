use crate::{
    classfile::class::Class,
    classloader::class_loader,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub fn create_class_object(class_name: &String,vm_stack:&mut Vec<StackFrame>,heap:&mut Heap,metaspace:&mut Metaspace) -> Result<u32,Throwable> {
    if let Some(&id) = heap.get_constant_pool_class(class_name) {
        return Ok(id);
    }
    let id = create_string_object(class_name.replace('/', "."),vm_stack,heap,metaspace)?;
    let mirror_class = String::from("java/lang/Class");
    let class0 = class_loader::init_class(&mirror_class, vm_stack, heap, metaspace)?;
    let obj_id: u32 = heap.create_object(class0)? as u32;
    for(key,v) in &class0.field_info {
       if key == "name" {
           heap.put_field_reference(obj_id,  v.offset, id);
           break;
       }
    }
    heap.put_into_class_constant_pool(class_name.clone(), obj_id as u32);
    Ok(obj_id as u32)
}

pub fn string_units(id: u32, heap: &Heap, metaspace: &Metaspace) -> Result<Vec<u16>, Throwable> {
    let class = &metaspace.classes[heap.get_object_class_id(id as usize)? as usize];
    let field = class.field_info.get("value")
        .ok_or_else(|| JvmError::no_such_field(&class.class_name, "value", "Missing String.value"))?;
    let array = heap.get_field_ptr(id, field.offset)
        .ok_or_else(|| Exception::null_pointer("String.value"))?;
    let units = (0..heap.get_array_length(array) as usize)
        .map(|i| heap.get_basic_array_element(array, i).1.unwrap() as u16)
        .collect();
    Ok(units)
}

pub fn convert_to_rust_string(
    msg: StackFrameValue,
    _vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<String, Throwable> {
    let StackFrameValue::Reference(id) = msg else {
        return Err(Exception::null_pointer("Null string").into());
    };
    Ok(String::from_utf16_lossy(&string_units(id, heap, metaspace)?))
}

pub fn create_string_object(str_value: String,vm_stack:&mut Vec<StackFrame>,heap:&mut Heap,metaspace:&mut Metaspace) -> Result<u32,Throwable> {
    let char_array_id = {
        let len = str_value.encode_utf16().count();
        let char_array_id = heap.create_basic_array(5, len as u32, 1)?;
        for (i, unit) in str_value.encode_utf16().enumerate() {
            heap.put_array_element(char_array_id as u32, i, u64::from(unit));
        }
        char_array_id
    };
    let class_name = String::from("java/lang/String");
    let class: &mut Class = class_loader::init_class(&class_name,vm_stack,heap,metaspace)?;
    let obj_id = heap.create_object(class)?;
    for (key,field) in &class.field_info {
        if key == "value" {
            //info!("######{}.{}.{}.{}####",obj_id,char_array_id,field.offset,str_value.len());
            heap.put_field_reference(obj_id as u32, field.offset, char_array_id as u32 );
        }
    }
    Ok(obj_id as u32)
}