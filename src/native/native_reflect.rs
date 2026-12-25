use crate::classloader::loader::Loader;
use crate::{
    classfile::class::{AttributeInfo, Class, ConstantPoolInfo, FieldAccessFlag, MethodAccessFlag},
    classloader::class_loader::init_class,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Null, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

// ConstantPool.constantPoolOop 保存声明类的 Class 对象。索引来自注解属性。
pub fn constant(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    use crate::common::value::StackFrameValue::{Double, Float, Long};
    let frame = stack.last_mut().unwrap();
    let index = frame.pop_int()? as usize;
    let Reference(owner) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("constantPoolOop").into());
    };
    frame.pop_reference()?;
    let id = super::native_access::resolve_mirror(owner, stack, heap, space)?;
    let class = &space.classes[id];
    let name = class.class_name.clone();
    let entry = class.constant_pool.get(index).filter(|_| index != 0);
    let value = match (op, entry) {
        ("getUTF8At0", Some(ConstantPoolInfo::Utf8(s))) => {
            let text = s.clone();
            let id = java::create_string_object(text.clone(), stack, heap, space)?;
            Reference(heap.intern_string(text.encode_utf16().collect(), id))
        }
        ("getIntAt0", Some(ConstantPoolInfo::Integer(i))) => Int(*i),
        ("getLongAt0", Some(ConstantPoolInfo::Long(i))) => Long(*i),
        ("getFloatAt0", Some(ConstantPoolInfo::Float(f))) => Float(*f),
        ("getDoubleAt0", Some(ConstantPoolInfo::Double(f))) => Double(*f),
        _ => {
            return Err(Exception::IllegalArgumentException(format!(
                "Invalid constant {name}#{index}"
            ))
            .into())
        }
    };
    stack.last_mut().unwrap().op_stack.push(value);
    Ok(())
}

pub fn define_class(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    owner: &str,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    if matches!(op, "defineClass1" | "defineClass2") {
        frame.pop_reference()?; // source
    }
    let protection_domain = if owner == "java/lang/reflect/Proxy" {
        None
    } else if let Reference(id) = frame.pop_reference()? {
        Some(id)
    } else {
        None
    };
    let unsafe_loader = if op == "defineClass" {
        Some(frame.pop_reference()?)
    } else {
        None
    };
    let bytes = if op == "defineClass2" {
        let len = frame.pop_int()?;
        let off = frame.pop_int()?;
        let buffer = super::native_io::pop_ref(frame)?;
        let fields = &space.classes[space.class_id("java/nio/Buffer")].field_info;
        let address = heap.get_field_i64(buffer, fields["address"].offset);
        let capacity = heap.get_field_i32(buffer, fields["capacity"].offset);
        let invalid = || Exception::IllegalArgumentException("Invalid class buffer".into());
        if off < 0 || len < 0 || off.checked_add(len).is_none_or(|end| end > capacity) {
            return Err(invalid().into());
        }
        super::native_unsafe::buffer(
            &mut heap.buffers.lock().unwrap(),
            address.checked_add(off as i64).ok_or_else(invalid)?,
        )?
        .get(..len as usize)
        .ok_or_else(invalid)?
        .to_vec()
    } else {
        let (id, range) = super::native_io::byte_range(frame, heap)?;
        range
            .map(|i| heap.get_basic_array_element(id, i).1.unwrap() as u8)
            .collect()
    };
    let name = frame.pop_reference()?;
    let receiver = frame.pop_reference()?;
    let loader = Loader::from_object(unsafe_loader.unwrap_or(receiver), space);
    let name = if name == Null {
        String::new()
    } else {
        java::convert_to_rust_string(name, stack, heap, space)?.replace('.', "/")
    };
    // 只信任 JDK 自己生成的序列化构造器，普通应用类即使同名也不享有权限。
    let serialization = op == "defineClass"
        && stack.len() >= 2
        && stack[stack.len() - 1].class_name == "sun/reflect/ClassDefiner"
        && stack[stack.len() - 2].class_name == "sun/reflect/MethodAccessorGenerator$1";
    let id = crate::classloader::class_loader::define_class(
        &name,
        bytes,
        crate::classloader::class_loader::Definition {
            loader,
            protection_domain,
            serialization,
        },
        stack,
        heap,
        space,
    )?;
    let mirror = java::class_mirror(id, stack, heap, space)?;
    stack.last_mut().unwrap().op_stack.push(Reference(mirror));
    Ok(())
}

pub fn caller_class(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    // Native 调用不另建栈帧，栈顶是发起查询的 Java 方法。
    let caller = stack.iter().rev().nth(1).map(|s| s.class);
    let value = match caller {
        Some(id) => Reference(java::class_mirror(id, stack, heap, space)?),
        None => Null,
    };
    stack.last_mut().unwrap().op_stack.push(value);
    Ok(())
}

fn type_name(descriptor: &str) -> Result<String, Throwable> {
    let name = match descriptor {
        "Z" => "boolean",
        "B" => "byte",
        "C" => "char",
        "S" => "short",
        "I" => "int",
        "J" => "long",
        "F" => "float",
        "D" => "double",
        "V" => "void",
        s if s.starts_with('[') => s,
        s if s.starts_with('L') && s.ends_with(';') => &s[1..s.len() - 1],
        _ => {
            return Err(JvmError::class_format(descriptor, "Invalid type descriptor", None).into())
        }
    };
    Ok(name.to_owned())
}

pub(super) fn signature(descriptor: &str) -> Result<(Vec<String>, String), Throwable> {
    let invalid = || JvmError::class_format(descriptor, "Invalid method descriptor", None);
    let mut rest = descriptor.strip_prefix('(').ok_or_else(invalid)?;
    let mut params = Vec::new();
    while !rest.starts_with(')') {
        let base = rest.trim_start_matches('[');
        let width = match base.as_bytes().first() {
            Some(b'L') => base.find(';').ok_or_else(invalid)? + 1,
            Some(b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z') => 1,
            _ => return Err(invalid().into()),
        };
        params.push(type_name(&rest[..rest.len() - base.len() + width])?);
        rest = &base[width..];
    }
    Ok((params, type_name(&rest[1..])?))
}

fn attribute<'a>(attrs: &'a [AttributeInfo], key: &str) -> Option<&'a [u8]> {
    attrs.iter().find_map(|a| match a {
        AttributeInfo::Reflection(name, bytes) if name == key => Some(bytes.as_slice()),
        _ => None,
    })
}

fn u16_at(data: &[u8], i: usize) -> u16 {
    u16::from_be_bytes([data[i], data[i + 1]])
}

fn inner(class: &Class) -> Option<(u16, u16)> {
    let data = attribute(&class.attribute_info, "InnerClasses")?;
    data.get(2..)?
        .chunks_exact(8)
        .find(|row| u16_at(row, 0) == class.this_class)
        .map(|row| (u16_at(row, 2), u16_at(row, 6)))
}

fn signature_text(class: &Class, attrs: &[AttributeInfo]) -> Option<String> {
    let data = attribute(attrs, "Signature")?.get(..2)?;
    match class.constant_pool.get(u16_at(data, 0) as usize)? {
        ConstantPoolInfo::Utf8(s) => Some(s.clone()),
        _ => None,
    }
}

fn annotation_bytes(
    data: &[u8],
    stack: &[StackFrame],
    heap: &mut Heap,
    space: &Metaspace,
) -> Result<u32, Throwable> {
    let array = heap
        .alloc(stack, space)
        .basic_array(8, data.len() as u32, 1)? as u32;
    for (i, b) in data.iter().enumerate() {
        heap.put_array_element(array, i, *b as u64);
    }
    Ok(array)
}

fn enclosing(class: &Class) -> Option<(String, Option<(String, String)>)> {
    let data = attribute(&class.attribute_info, "EnclosingMethod")?.get(..4)?;
    let owner = class.class_name_at(u16_at(data, 0))?.clone();
    let index = u16_at(data, 2);
    if index == 0 {
        return Some((owner, None));
    }
    let ConstantPoolInfo::NameAndType(n, d) = class.constant_pool.get(index as usize)? else {
        return None;
    };
    let ConstantPoolInfo::Utf8(name) = class.constant_pool.get(*n as usize)? else {
        return None;
    };
    let ConstantPoolInfo::Utf8(desc) = class.constant_pool.get(*d as usize)? else {
        return None;
    };
    Some((owner, Some((name.clone(), desc.clone()))))
}

struct Member {
    slot: usize,
    name: String,
    descriptor: String,
    flags: u16,
    exceptions: Vec<String>,
    signature: Option<String>,
    annotations: Option<Vec<u8>>,
    parameter_annotations: Option<Vec<u8>>,
    annotation_default: Option<Vec<u8>>,
}

fn members(class: &Class, kind: &str, public_only: bool) -> Result<Vec<Member>, Throwable> {
    let mut result = Vec::new();
    if kind == "Field" {
        for (slot, f) in class.field_info.values().enumerate() {
            if !public_only || FieldAccessFlag::Public.is_set(f.access_flag) {
                result.push(Member {
                    slot,
                    name: f.field_name.clone(),
                    descriptor: f.descriptor.clone(),
                    flags: f.access_flag,
                    exceptions: Vec::new(),
                    parameter_annotations: None,
                    annotation_default: None,
                    signature: signature_text(class, &f.attributes),
                    annotations: attribute(&f.attributes, "RuntimeVisibleAnnotations")
                        .map(Vec::from),
                });
            }
        }
        return Ok(result);
    }
    let utf8 = |index: u16| match class.constant_pool.get(index as usize) {
        Some(ConstantPoolInfo::Utf8(text)) => Ok(text.clone()),
        _ => Err(JvmError::class_format(
            &class.class_name,
            "Invalid member index",
            None,
        )),
    };
    for (slot, m) in class.method_info.iter().enumerate() {
        if public_only && !MethodAccessFlag::Public.is_set(m.access_flag) {
            continue;
        }
        let name = utf8(m.name_index)?;
        if name == "<clinit>" || (name == "<init>") != (kind == "Constructor") {
            continue;
        }
        let mut exceptions = Vec::new();
        for attr in &m.attributes {
            if let AttributeInfo::Exceptions(indices) = attr {
                for &index in indices {
                    let name = class.class_name_at(index).ok_or_else(|| {
                        JvmError::class_format(&class.class_name, "Invalid exception type", None)
                    })?;
                    exceptions.push(name.clone());
                }
            }
        }
        result.push(Member {
            slot,
            name,
            descriptor: utf8(m.descriptor_index)?,
            flags: m.access_flag,
            signature: signature_text(class, &m.attributes),
            parameter_annotations: attribute(&m.attributes, "RuntimeVisibleParameterAnnotations")
                .map(Vec::from),
            annotation_default: attribute(&m.attributes, "AnnotationDefault").map(Vec::from),
            annotations: attribute(&m.attributes, "RuntimeVisibleAnnotations").map(Vec::from),
            exceptions,
        });
    }
    Ok(result)
}

fn mirrors(
    loader: Loader,
    names: &[String],
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<u32, Throwable> {
    let class = space.class_id("java/lang/Class");
    let array = heap
        .alloc(stack, space)
        .reference_array(class as u32, names.len() as u32, 1, 12)? as u32;
    for (i, name) in names.iter().enumerate() {
        let id = java::resolved_mirror(loader, name, stack, heap, space)?;
        heap.put_array_element(array, i, id.into());
    }
    Ok(array)
}

const DEFAULT_MODIFIERS: i32 = 0x0411; // public final abstract
const CLASS_MODIFIERS: u16 = 0x7611; // 排除 ACC_SUPER 等不对反射暴露的标志

pub fn query(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let public_only = matches!(
        op,
        "getDeclaredMethods0" | "getDeclaredFields0" | "getDeclaredConstructors0"
    ) && frame.pop_int()? != 0;
    let Reference(owner) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("Class").into());
    };
    let name = super::native_access::class_name(owner, heap, space)?;
    let loader = heap.mirror_loader(owner);
    let array = name.starts_with('[');
    let primitive = matches!(
        name.as_str(),
        "void" | "boolean" | "byte" | "short" | "char" | "int" | "long" | "float" | "double"
    );
    let class: Option<&Class> = if array || primitive {
        None
    } else {
        let id = super::native_access::resolve_mirror(owner, stack, heap, space)?;
        Some(&space.classes[id])
    };
    let interface = class.is_some_and(Class::is_interface);
    let value = match op {
        "hasStaticInitializer" => Int(i32::from(class.is_some_and(|c| {
            c.method_info
                .iter()
                .any(|method| method.method_name == "<clinit>")
        }))),
        "getClassAccessFlags" => Int(class.map_or(DEFAULT_MODIFIERS, |c| c.access_flags as i32)),
        "getModifiers" => Int(class.map_or(DEFAULT_MODIFIERS, |c| {
            inner(c).map_or(c.access_flags & CLASS_MODIFIERS, |(_, flags)| flags) as i32
        })),
        "getGenericSignature0" => match class.and_then(|c| signature_text(c, &c.attribute_info)) {
            Some(text) => Reference(java::create_string_object(text, stack, heap, space)?),
            None => Null,
        },
        "getProtectionDomain0" => class
            .and_then(|c| c.protection_domain)
            .map_or(Null, Reference),
        "getConstantPool" => {
            let cp = init_class(&"sun/reflect/ConstantPool".into(), stack, heap, space)?.id;
            let id = heap.alloc(stack, space).object(cp)? as u32;
            heap.put_field_reference(
                id,
                space.classes[cp].field_info["constantPoolOop"].offset,
                owner,
            );
            Reference(id)
        }
        "getRawAnnotations" | "getRawTypeAnnotations" => {
            let key = if op == "getRawAnnotations" {
                "RuntimeVisibleAnnotations"
            } else {
                "RuntimeVisibleTypeAnnotations"
            };
            match class.and_then(|c| attribute(&c.attribute_info, key)) {
                Some(bytes) => Reference(annotation_bytes(bytes, stack, heap, space)?),
                None => Null,
            }
        }
        "getDeclaredClasses0" => {
            let mut names = Vec::new();
            if let Some(c) = class {
                if let Some(data) =
                    attribute(&c.attribute_info, "InnerClasses").and_then(|d| d.get(2..))
                {
                    for row in data.chunks_exact(8) {
                        if u16_at(row, 2) == c.this_class {
                            if let Some(name) = c.class_name_at(u16_at(row, 0)) {
                                names.push(name.clone());
                            }
                        }
                    }
                }
            }
            Reference(mirrors(loader, &names, stack, heap, space)?)
        }
        "getDeclaringClass0" => match class.and_then(|c| c.class_name_at(inner(c)?.0)).cloned() {
            Some(name) => Reference(java::resolved_mirror(loader, &name, stack, heap, space)?),
            None => Null,
        },
        "getEnclosingMethod0" => match class.and_then(enclosing) {
            None => Null,
            Some((owner, method)) => {
                let a = heap.alloc(stack, space).reference_array(
                    space.class_id("java/lang/Object") as u32,
                    3,
                    1,
                    12,
                )? as u32;
                let declaring = java::resolved_mirror(loader, &owner, stack, heap, space)?;
                heap.put_array_element(a, 0, declaring.into());
                if let Some((name, desc)) = method {
                    for (idx, text) in [name, desc].into_iter().enumerate() {
                        let id = java::create_string_object(text, stack, heap, space)?;
                        heap.put_array_element(a, idx + 1, id.into());
                    }
                }
                Reference(a)
            }
        },
        "isArray" => Int(array as i32),
        "isPrimitive" => Int(primitive as i32),
        "getComponentType" => match name.strip_prefix('[') {
            Some(component) => Reference(java::resolved_mirror(
                loader,
                &type_name(component)?,
                stack,
                heap,
                space,
            )?),
            None => Null,
        },
        "isInterface" => Int(interface as i32),
        "getSuperclass" => {
            let parent = if array {
                Some("java/lang/Object".to_owned())
            } else if interface {
                None
            } else {
                class.and_then(|c| c.class_name_at(c.super_class)).cloned()
            };
            match parent {
                Some(parent) => {
                    Reference(java::resolved_mirror(loader, &parent, stack, heap, space)?)
                }
                None => Null,
            }
        }
        "getInterfaces0" => {
            let mut names = Vec::new();
            if array {
                names.extend(["java/lang/Cloneable".into(), "java/io/Serializable".into()]);
            } else if let Some(c) = class {
                for &index in &c.interfaces {
                    names.push(
                        c.class_name_at(index)
                            .ok_or_else(|| {
                                JvmError::class_format(&name, "Invalid interface", None)
                            })?
                            .clone(),
                    );
                }
            }
            Reference(mirrors(loader, &names, stack, heap, space)?)
        }
        "getDeclaredFields0" | "getDeclaredMethods0" | "getDeclaredConstructors0" => {
            let kind = match op {
                "getDeclaredFields0" => "Field",
                "getDeclaredMethods0" => "Method",
                _ => "Constructor",
            };
            let items = match class {
                Some(c) => members(c, kind, public_only)?,
                None => Vec::new(),
            };
            let member_class =
                init_class(&format!("java/lang/reflect/{kind}"), stack, heap, space)?.id;
            let result = heap.alloc(stack, space).reference_array(
                member_class as u32,
                items.len() as u32,
                1,
                12,
            )? as u32;
            for (i, item) in items.into_iter().enumerate() {
                let mut refs = vec![("clazz", owner)];
                if let Some(text) = item.signature {
                    refs.push((
                        "signature",
                        java::create_string_object(text, stack, heap, space)?,
                    ));
                }
                if let Some(bytes) = item.annotations {
                    refs.push(("annotations", annotation_bytes(&bytes, stack, heap, space)?));
                } else if kind == "Field" {
                    // 未声明运行时注解时，直接缓存空结果，避免为解析空字节调用 SharedSecrets。
                    let collections = "java/util/Collections".to_owned();
                    let c = init_class(&collections, stack, heap, space)?;
                    if let Reference(empty) = *c.field_info["EMPTY_MAP"].value.lock().unwrap() {
                        refs.push(("declaredAnnotations", empty));
                    }
                }
                if let Some(bytes) = item.parameter_annotations {
                    refs.push((
                        "parameterAnnotations",
                        annotation_bytes(&bytes, stack, heap, space)?,
                    ));
                }
                if let Some(bytes) = item.annotation_default {
                    refs.push((
                        "annotationDefault",
                        annotation_bytes(&bytes, stack, heap, space)?,
                    ));
                }
                if kind != "Constructor" {
                    // Class.searchFields 和 searchMethods 按引用比较已驻留的成员名。
                    let text = java::create_string_object(item.name.clone(), stack, heap, space)?;
                    refs.push((
                        "name",
                        heap.intern_string(item.name.encode_utf16().collect(), text),
                    ));
                }
                if kind == "Field" {
                    refs.push((
                        "type",
                        java::resolved_mirror(
                            loader,
                            &type_name(&item.descriptor)?,
                            stack,
                            heap,
                            space,
                        )?,
                    ));
                } else {
                    let (params, ret) = signature(&item.descriptor)?;
                    refs.push((
                        "parameterTypes",
                        mirrors(loader, &params, stack, heap, space)?,
                    ));
                    refs.push((
                        "exceptionTypes",
                        mirrors(loader, &item.exceptions, stack, heap, space)?,
                    ));
                    if kind == "Method" {
                        refs.push((
                            "returnType",
                            java::resolved_mirror(loader, &ret, stack, heap, space)?,
                        ));
                    }
                }
                let class = &space.classes[member_class];
                let obj = heap.alloc(stack, space).object(class.id)? as u32;
                for (key, value) in refs {
                    heap.put_field_reference(obj, class.field_info[key].offset, value);
                }
                heap.put_field_i32(obj, class.field_info["slot"].offset, item.slot as i32);
                heap.put_field_i32(obj, class.field_info["modifiers"].offset, item.flags.into());
                heap.put_array_element(result, i, obj.into());
            }
            Reference(result)
        }
        _ => unreachable!(),
    };
    stack.last_mut().unwrap().op_stack.push(value);
    Ok(())
}

// 类型注解的目标位置和类型路径由 JDK 的 TypeAnnotationParser 解析。
pub(super) fn type_annotations(
    stack: &mut [StackFrame],
    heap: &mut Heap,
    space: &Metaspace,
    field: bool,
) -> Result<(), Throwable> {
    let Reference(id) = stack.last_mut().unwrap().pop_reference()? else {
        return Err(Exception::null_pointer("Missing member").into());
    };
    let (owner, slot) = super::native_access::member(id, heap, space)?;
    let class = &space.classes[owner];
    let attrs = if field {
        class.field_info.values().nth(slot).map(|f| &f.attributes)
    } else {
        class.method_info.get(slot).map(|m| &m.attributes)
    }
    .ok_or_else(|| Exception::IllegalArgumentException("Invalid member slot".into()))?;
    let result = match attribute(attrs, "RuntimeVisibleTypeAnnotations") {
        Some(bytes) => Reference(annotation_bytes(bytes, stack, heap, space)?),
        None => Null,
    };
    stack.last_mut().unwrap().op_stack.push(result);
    Ok(())
}

// 没有 -parameters 时返回 null，由 JDK 的 Executable 合成 arg0 等参数名。
pub fn parameters(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let Reference(executable) = frame.pop_reference()? else {
        return Err(Exception::null_pointer("Executable").into());
    };
    let (owner, slot) = super::native_access::member(executable, heap, space)?;
    let invalid = || Exception::IllegalArgumentException("Invalid MethodParameters".into());
    let class = &space.classes[owner];
    let method = class.method_info.get(slot).ok_or_else(invalid)?;
    let Some(data) = attribute(&method.attributes, "MethodParameters") else {
        frame.op_stack.push(Null);
        return Ok(());
    };
    let (&count, rows) = data.split_first().ok_or_else(invalid)?;
    if rows.len() != count as usize * 4 {
        return Err(invalid().into());
    }
    let mut parameters = Vec::new();
    for row in rows.chunks_exact(4) {
        let name = match u16_at(row, 0) {
            0 => None,
            i => match class.constant_pool.get(i as usize) {
                Some(ConstantPoolInfo::Utf8(s)) => Some(s.clone()),
                _ => return Err(invalid().into()),
            },
        };
        parameters.push((name, u16_at(row, 2)));
    }
    let ty = init_class(&"java/lang/reflect/Parameter".into(), stack, heap, space)?.id;
    let array = heap
        .alloc(stack, space)
        .reference_array(ty as u32, count.into(), 1, 12)? as u32;
    for (i, (name, modifiers)) in parameters.into_iter().enumerate() {
        let name = match name {
            Some(s) => java::create_string_object(s, stack, heap, space)?,
            None => 0,
        };
        let class = &space.classes[ty];
        let obj = heap.alloc(stack, space).object(class.id)? as u32;
        let fields = &class.field_info;
        heap.put_field_u32(obj, fields["name"].offset, name);
        heap.put_field_i32(obj, fields["modifiers"].offset, modifiers.into());
        heap.put_field_reference(obj, fields["executable"].offset, executable);
        heap.put_field_i32(obj, fields["index"].offset, i as i32);
        heap.put_array_element(array, i, obj.into());
    }
    stack.last_mut().unwrap().op_stack.push(Reference(array));
    Ok(())
}
