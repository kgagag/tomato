use crate::{
    classfile::class::{AttributeInfo, Class, ConstantPoolInfo},
    classloader::class_loader::{find_class, read_class_file},
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Null, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

pub fn caller_class(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    // Native 调用不另建栈帧，栈顶是发起查询的 Java 方法。
    let caller = stack.iter().rev().nth(1).map(|s| s.class_name.clone());
    let value = match caller {
        Some(name) => Reference(java::create_class_object(&name, stack, heap, space)?),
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

fn signature(descriptor: &str) -> Result<(Vec<String>, String), Throwable> {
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

fn annotation_bytes(data: &[u8], heap: &mut Heap) -> Result<u32, Throwable> {
    let array = heap.create_basic_array(8, data.len() as u32, 1)? as u32;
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
}

fn members(class: &Class, kind: &str, public_only: bool) -> Result<Vec<Member>, Throwable> {
    let mut result = Vec::new();
    if kind == "Field" {
        for (slot, f) in class.field_info.values().enumerate() {
            if !public_only || f.access_flag & 1 != 0 {
                result.push(Member {
                    slot,
                    name: f.field_name.clone(),
                    descriptor: f.descriptor.clone(),
                    flags: f.access_flag,
                    exceptions: Vec::new(),
                    signature: signature_text(class, &f.atrributes),
                    annotations: attribute(&f.atrributes, "RuntimeVisibleAnnotations")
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
        if public_only && m.access_flag & 1 == 0 {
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
            annotations: attribute(&m.attributes, "RuntimeVisibleAnnotations").map(Vec::from),
            exceptions,
        });
    }
    Ok(result)
}

fn mirrors(
    names: &[String],
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<u32, Throwable> {
    let class = space.class_map["java/lang/Class"];
    let array = heap.create_reference_array(class as u32, names.len() as u32, 1, 12)? as u32;
    for (i, name) in names.iter().enumerate() {
        let id = java::create_class_object(name, stack, heap, space)?;
        heap.put_array_element(array, i, id.into());
    }
    Ok(array)
}

pub fn query(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let public_only = op.starts_with("getDeclared") && frame.popi64() != 0;
    let Some(Reference(owner)) = frame.op_stack.pop() else {
        return Err(Exception::null_pointer("Class").into());
    };
    let offset = space.classes[space.class_map["java/lang/Class"]].field_info["name"].offset;
    let id = heap
        .get_field_ptr(owner, offset)
        .ok_or_else(|| Exception::null_pointer("Class.name"))?;
    let name = java::convert_to_rust_string(Reference(id), stack, heap, space)?.replace('.', "/");
    let array = name.starts_with('[');
    let primitive = matches!(
        name.as_str(),
        "void" | "boolean" | "byte" | "short" | "char" | "int" | "long" | "float" | "double"
    );
    // 优先使用已加载类。类字面量可能只有 Class 镜像，此时只读取元数据。
    let parsed;
    let class = if array || primitive {
        None
    } else if let Some(&id) = space.class_map.get(&name) {
        Some(&space.classes[id])
    } else {
        parsed = read_class_file(&name)?;
        Some(&parsed)
    };
    let interface = class.is_some_and(|c| c.access_flags & 0x0200 != 0);
    let value = match op {
        "getClassAccessFlags" => Int(class.map_or(0x0411, |c| c.access_flags as i32)),
        "getModifiers" => Int(class.map_or(0x0411, |c| {
            inner(c).map_or(c.access_flags & 0x7611, |(_, flags)| flags) as i32
        })),
        "getGenericSignature0" => match class.and_then(|c| signature_text(c, &c.attribute_info)) {
            Some(text) => Reference(java::create_string_object(text, stack, heap, space)?),
            None => Null,
        },
        "getRawAnnotations" => {
            match class.and_then(|c| attribute(&c.attribute_info, "RuntimeVisibleAnnotations")) {
                Some(bytes) => Reference(annotation_bytes(bytes, heap)?),
                None => Null,
            }
        }
        "getDeclaringClass0" => match class.and_then(|c| c.class_name_at(inner(c)?.0)).cloned() {
            Some(name) => Reference(java::create_class_object(&name, stack, heap, space)?),
            None => Null,
        },
        "getEnclosingMethod0" => match class.and_then(enclosing) {
            None => Null,
            Some((owner, method)) => {
                let a = heap.create_reference_array(
                    space.class_map["java/lang/Object"] as u32,
                    3,
                    1,
                    12,
                )? as u32;
                let declaring = java::create_class_object(&owner, stack, heap, space)?;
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
                Some(parent) => Reference(java::create_class_object(&parent, stack, heap, space)?),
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
            Reference(mirrors(&names, stack, heap, space)?)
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
                find_class(&format!("java/lang/reflect/{kind}"), stack, heap, space)?.id;
            let result =
                heap.create_reference_array(member_class as u32, items.len() as u32, 1, 12)? as u32;
            for (i, item) in items.into_iter().enumerate() {
                let mut refs = vec![("clazz", owner)];
                if let Some(text) = item.signature {
                    refs.push((
                        "signature",
                        java::create_string_object(text, stack, heap, space)?,
                    ));
                }
                if let Some(bytes) = item.annotations {
                    refs.push(("annotations", annotation_bytes(&bytes, heap)?));
                } else if kind == "Field" {
                    // 未声明运行时注解时，直接缓存空结果，避免为解析空字节调用 SharedSecrets。
                    let collections = "java/util/Collections".to_owned();
                    let c = find_class(&collections, stack, heap, space)?;
                    if let Reference(empty) = c.field_info["EMPTY_MAP"].value {
                        refs.push(("declaredAnnotations", empty));
                    }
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
                        java::create_class_object(
                            &type_name(&item.descriptor)?,
                            stack,
                            heap,
                            space,
                        )?,
                    ));
                } else {
                    let (params, ret) = signature(&item.descriptor)?;
                    refs.push(("parameterTypes", mirrors(&params, stack, heap, space)?));
                    refs.push((
                        "exceptionTypes",
                        mirrors(&item.exceptions, stack, heap, space)?,
                    ));
                    if kind == "Method" {
                        refs.push((
                            "returnType",
                            java::create_class_object(&ret, stack, heap, space)?,
                        ));
                    }
                }
                let class = &space.classes[member_class];
                let obj = heap.create_object(class)? as u32;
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
