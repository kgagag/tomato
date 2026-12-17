use std::f32::consts::E;

use log::info;

use crate::{
    common::{
        error::{Exception, JvmError, Throwable}, param::DataType,
        stack_frame::StackFrame, value::StackFrameValue,
    },
    interpreter::instructions::opcode_instanceof::matches_class,
    runtime::{
        heap::{self, Heap},
        metaspace::Metaspace,
    },
    utils::java,
};

pub fn clone_object(
    frame: &mut StackFrame,
    heap: &mut Heap,
    metaspace: &Metaspace,
) -> Result<(), Throwable> {
    let Some(StackFrameValue::Reference(id)) = frame.op_stack.pop() else {
        return Err(Exception::null_pointer("Object.clone").into());
    };
    let copy = if heap.is_array(id as usize) {
        let (component, atype, rank) = heap.get_array_info(id);
        let len = heap.get_array_length(id);
        let copy = if rank == 1 && atype != 12 {
            heap.create_basic_array(atype, len, rank)?
        } else {
            heap.create_reference_array(component.unwrap_or(0), len, rank, atype)?
        };
        for i in 0..len as usize {
            let (_, value) = heap.get_array_element(id, i);
            heap.put_array_element(copy as u32, i, value.unwrap_or(0));
        }
        copy
    } else {
        let class_id = heap.get_object_class_id(id as usize)? as usize;
        let class = &metaspace.classes[class_id];
        if !matches_class(class_id, "java/lang/Cloneable", metaspace) {
            let name = class.class_name.replace('/', ".");
            return Err(Exception::CloneNotSupportedException(name).into());
        }
        heap.clone_instance(id, class)?
    };
    frame.op_stack.push(StackFrameValue::Reference(copy as u32));
    Ok(())
}

pub fn hash_code(frame: &mut StackFrame) {
    let sfv: StackFrameValue = frame.op_stack.pop().unwrap();
    match sfv {
        StackFrameValue::Reference(id) => frame.op_stack.push(StackFrameValue::Int(id as i32)),
        // Object.hashCode 的空接收者已由调用指令拦截。identityHashCode(null) 返回 0。
        StackFrameValue::Null => frame.op_stack.push(StackFrameValue::Int(0)),
        _ => panic!(),
    }
}

pub fn get_class(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let sfv: StackFrameValue = vm_stack[frame_index].op_stack.pop().unwrap();
    match sfv {
        StackFrameValue::Reference(id) => {
            if !heap.is_array(id as usize) {
                let class_id: u32 = heap.get_object_class_id(id as usize)?;
                //metaspace.classes[class_id as usize].class_name.clone();
                let class_obj = heap.get_constant_pool_class(& metaspace.classes[class_id as usize].class_name);
                if class_obj.is_some() {
                    vm_stack[frame_index]
                        .op_stack
                        .push(StackFrameValue::Reference(*class_obj.unwrap()));
                } else {
                    let class_name = &metaspace.classes[class_id as usize].class_name.clone();
                    let class_obj_id =
                        java::create_class_object(class_name, vm_stack, heap, metaspace)?;
                    heap.put_into_class_constant_pool(class_name.clone(), class_obj_id);
                    vm_stack[frame_index]
                        .op_stack
                        .push(StackFrameValue::Reference(class_obj_id))
                }
            } else {
                let (class_id, atype, dimension) = heap.get_array_info(id);
                let class_name = {
                    if class_id.is_some(){
                        get_basic_array_class_name(Some( metaspace.classes[class_id.unwrap() as usize].class_name.clone()),atype, dimension)?
                    }else{
                        get_basic_array_class_name(None,atype, dimension)?
                    }
                };
                let class_obj_id =
                    java::create_class_object(&class_name, vm_stack, heap, metaspace)?;
                 vm_stack[frame_index]
                    .op_stack
                    .push(StackFrameValue::Reference(class_obj_id))
            }
            Ok(())
        }
        _ => panic!(),
    }
}

fn get_basic_array_class_name(string:Option<String>, atype: u8, dimension: u8) -> Result<String,Throwable> {
    let mut class_name: String = String::from("");
    for _i in 0..dimension {
        class_name.push('[');
    }
    if atype == 4 {
        // array_type = DataType::Boolean;
        class_name.push('Z');
    } else if atype == 5 {
        // array_type = DataType::Char;
        class_name.push('C');
    } else if atype == 6 {
        // array_type = DataType::Float;
        class_name.push('F');
    } else if atype == 7 {
        //  array_type = DataType::Double;
        class_name.push('D');
    } else if atype == 8 {
        //  array_type = DataType::Byte;
        class_name.push('B');
    } else if atype == 9 {
        // array_type = DataType::Short;
        class_name.push('S');
    } else if atype == 10 {
        // array_type = DataType::Int;
        class_name.push('I');
    } else if atype == 11 {
        // array_type = DataType::Long;
        class_name.push('J');
    }else if atype == 12 {
        // array_type = DataType::Object;
        class_name.push('L');
        class_name.push_str(string.unwrap().as_str());
        class_name.push(';');
    }
    else {
         return Err(Throwable::Error(
            crate::common::error::JvmError::InternalError {
                message: "Internal error".to_string(),
                line_number: line!(),
                file_name: file!().to_string(),
            },
        ));
    }
    Ok(class_name)
}
