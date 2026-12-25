use crate::classloader::loader::{self, Loader};
use crate::{
    classloader::class_loader,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

pub fn create_class_object(
    class_name: &str,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<u32, Throwable> {
    let loader = match loader::element(class_name) {
        Some(name) if class_loader::bootstrap_jar(name).is_none() => Loader::Application,
        _ => Loader::Bootstrap,
    };
    mirror_in(loader, class_name, vm_stack, heap, metaspace)
}

pub(crate) fn class_mirror(
    id: usize,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<u32, Throwable> {
    let class = &space.classes[id];
    if let Some(mirror) = heap.class_mirror(class.loader, &class.class_name) {
        return Ok(mirror);
    }
    mirror_in(class.loader, &class.class_name.clone(), stack, heap, space)
}

// 描述符中的类名由声明方解析。数组和最内层引用元素使用同一加载器。
pub(crate) fn resolved_mirror(
    loader: Loader,
    name: &str,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<u32, Throwable> {
    let Some(base) = loader::element(name) else {
        return mirror_in(Loader::Bootstrap, name, stack, heap, space);
    };
    if let Some(id) = space.loaded(loader, base) {
        return mirror_in(space.classes[id].loader, name, stack, heap, space);
    }
    if matches!(loader, Loader::User(_)) {
        let id = loader::resolve(loader, &base.to_owned(), stack, heap, space)?;
        return mirror_in(space.classes[id].loader, name, stack, heap, space);
    }
    create_class_object(name, stack, heap, space)
}

pub(crate) fn mirror_in(
    loader: Loader,
    class_name: &str,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<u32, Throwable> {
    if let Some(id) = heap.class_mirror(loader, class_name) {
        return Ok(id);
    }
    // Class.getName 和字节码中的同名字符串常量共享驻留对象。
    let name = class_name.replace('/', ".");
    let units = name.encode_utf16().collect::<Vec<_>>();
    let id = match heap.get_constant_string_pool(&units) {
        Some(id) => id,
        None => {
            let id = create_string_object(name, vm_stack, heap, metaspace)?;
            heap.intern_string(units, id)
        }
    };
    // 动态 intern 表不保活字符串，创建 Class 的过程中还需要它。
    let base = heap.roots.enter();
    heap.roots.temporary.push(id);
    let result = (|| {
        let class_id =
            class_loader::init_class(&"java/lang/Class".into(), vm_stack, heap, metaspace)?.id;
        let obj_id = heap.alloc(vm_stack, metaspace).object(class_id)? as u32;
        if let Some(field) = metaspace.classes[class_id].field_info.get("name") {
            heap.put_field_reference(obj_id, field.offset, id);
        }
        // JDK 8 从 Class.classLoader 读取定义加载器。数组沿用最内层元素的加载器。
        if let StackFrameValue::Reference(object) = loader.object(metaspace) {
            heap.put_field_reference(
                obj_id,
                metaspace.classes[class_id].field_info["classLoader"].offset,
                object,
            );
        }
        Ok(heap.publish_mirror(loader, class_name.to_owned(), obj_id))
    })();
    heap.roots.leave(base);
    result
}

pub fn string_units(id: u32, heap: &Heap, metaspace: &Metaspace) -> Result<Vec<u16>, Throwable> {
    let class = &metaspace.classes[heap.get_object_class_id(id as usize)? as usize];
    if class.class_name != "java/lang/String" {
        return Err(Exception::IllegalArgumentException("Expected a String".into()).into());
    }
    let field = class.field_info.get("value").ok_or_else(|| {
        JvmError::no_such_field(&class.class_name, "value", "Missing String.value")
    })?;
    let array = heap
        .get_field_ptr(id, field.offset)
        .ok_or_else(|| Exception::null_pointer("String.value"))?;
    let chars = heap
        .char_array(array)
        .ok_or_else(|| Exception::IllegalStateException("String.value must be a char[]".into()))?;
    Ok(chars.iter().collect())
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
    Ok(String::from_utf16_lossy(&string_units(
        id, heap, metaspace,
    )?))
}

pub fn create_string_object(
    str_value: String,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<u32, Throwable> {
    let char_array_id = {
        let len = str_value.encode_utf16().count();
        let char_array_id = heap
            .alloc(vm_stack, metaspace)
            .basic_array(5, len as u32, 1)?;
        for (i, unit) in str_value.encode_utf16().enumerate() {
            heap.put_array_element(char_array_id as u32, i, u64::from(unit));
        }
        char_array_id
    };
    let class_name = String::from("java/lang/String");
    let class_id = class_loader::init_class(&class_name, vm_stack, heap, metaspace)?.id;
    let obj_id = heap.alloc(vm_stack, metaspace).object(class_id)?;
    for (key, field) in &metaspace.classes[class_id].field_info {
        if key == "value" {
            heap.put_field_reference(obj_id as u32, field.offset, char_array_id as u32);
        }
    }
    Ok(obj_id as u32)
}
// ConstantValue 与 ldc 必须返回同一个驻留字符串。
pub(crate) fn string_literal(
    text: String,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<u32, Throwable> {
    let units = text.encode_utf16().collect::<Vec<_>>();
    let id = match heap.get_constant_string_pool(&units) {
        Some(id) => id,
        None => {
            let id = create_string_object(text, stack, heap, space)?;
            heap.intern_string(units, id)
        }
    };
    heap.protect(id);
    heap.roots.world.literals.lock().unwrap().insert(id);
    Ok(id)
}

// 构造 String[] 期间可能触发 GC，先保护尚未交给调用方的数组和字符串。
pub fn string_array(
    args: Vec<String>,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<u32, Throwable> {
    let base = heap.roots.enter();
    let result = (|| {
        let class = class_loader::find_class(&"java/lang/String".into(), stack, heap, space)?.id;
        let array =
            heap.alloc(stack, space)
                .reference_array(class as u32, args.len() as u32, 1, 12)? as u32;
        for (i, arg) in args.into_iter().enumerate() {
            let id = create_string_object(arg, stack, heap, space)?;
            heap.put_reference_array_element(array, i, id.into());
        }
        Ok(array)
    })();
    heap.roots.leave(base);
    result
}
