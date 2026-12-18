use crate::{
    classloader::class_loader::{find_class, init_class},
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

pub fn desired_assertion_status0(frame: &mut StackFrame) {
    frame.op_stack.pop();
    // 暂时默认不开启
    frame.op_stack.push(StackFrameValue::Int(0))
}

pub fn for_name(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
    initialize: bool,
) -> Result<(), Throwable> {
    let frame_index = vm_stack.len() - 1;
    let sfv = vm_stack[frame_index].op_stack.pop()
        .ok_or_else(|| Exception::null_pointer("Class.forName"))?;
    let rust_string = java::convert_to_rust_string(sfv, vm_stack, heap, metaspace)?;
    let not_found = || Exception::class_not_found(&rust_string, &rust_string);
    // forName 接受 Java 二进制名称，不能把外部传入的斜杠当成包分隔符。
    if rust_string.contains('/') {
        return Err(not_found().into());
    }
    let name = rust_string.replace('.', "/");
    // 数组只需解析引用元素的类型，不初始化元素类。
    let target = if name.starts_with('[') {
        let (_, _, component) = crate::interpreter::instructions::opcode_array::array_type(&name)
            .ok_or_else(not_found)?;
        component
    } else {
        Some(name.as_str())
    };
    if let Some(target) = target {
        let target = target.to_owned();
        match find_class(&target, vm_stack, heap, metaspace) {
            Err(Throwable::Error(JvmError::NoClassDefFoundError { class_name, .. })) if class_name == target => {
                return Err(not_found().into());
            }
            result => { result?; }
        }
        if initialize && !name.starts_with('[') {
            init_class(&target, vm_stack, heap, metaspace)?;
        }
    }
    let class_reference_id = java::create_class_object(&name, vm_stack, heap, metaspace)?;
    vm_stack[frame_index]
        .op_stack
        .push(StackFrameValue::Reference(class_reference_id));
    Ok(())
}

pub fn get_primitive_class(
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let value = vm_stack.last_mut().unwrap().op_stack.pop().unwrap();
    let name = java::convert_to_rust_string(value, vm_stack, heap, metaspace)?;
    match name.as_str() {
        "boolean" | "byte" | "char" | "short" | "int" | "long" | "float" | "double" | "void" => {}
        _ => return Err(Exception::IllegalArgumentException(name).into()),
    }
    let id = java::create_class_object(&name, vm_stack, heap, metaspace)?;
    vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(id));
    Ok(())
}

pub fn test_type(
    frame: &mut StackFrame,
    heap: &Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    use crate::interpreter::instructions::opcode_instanceof::{assignable, reference_name};
    let mirror = |id| -> Result<String, Throwable> {
        let fields = &space.classes[space.class_map["java/lang/Class"]].field_info;
        let name = heap.get_field_ptr(id, fields["name"].offset)
            .ok_or_else(|| Exception::null_pointer("Class.name"))?;
        Ok(String::from_utf16_lossy(&java::string_units(name, heap, space)?).replace('.', "/"))
    };
    let arg = frame.op_stack.pop().unwrap();
    let Some(StackFrameValue::Reference(owner)) = frame.op_stack.pop() else {
        return Err(Exception::null_pointer("Class").into());
    };
    let target = mirror(owner)?;
    let result = match arg {
        StackFrameValue::Reference(id) => {
            let actual = if op == "isInstance" { reference_name(id, heap, space)? } else { mirror(id)? };
            assignable(&actual, &target, space)?
        }
        StackFrameValue::Null if op == "isInstance" => false,
        _ => return Err(Exception::null_pointer("Class.isAssignableFrom").into()),
    };
    frame.op_stack.push(StackFrameValue::Int(result as i32));
    Ok(())
}

pub fn read_resource(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let source = frame.pop_int()?;
    let arg = frame.op_stack.pop().unwrap();
    let name = java::convert_to_rust_string(arg, stack, heap, space)?;
    let result = match crate::classloader::class_loader::read_resource(&name, source.into()) {
        Some(bytes) => {
            let array = heap.create_basic_array(8, bytes.len() as u32, 1)? as u32;
            for (i, byte) in bytes.into_iter().enumerate() {
                heap.put_array_element(array, i, byte.into());
            }
            StackFrameValue::Reference(array)
        }
        None => StackFrameValue::Null,
    };
    stack.last_mut().unwrap().op_stack.push(result);
    Ok(())
}
