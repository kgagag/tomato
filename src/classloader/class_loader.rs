use crate::classfile::class::{AttributeInfo, BootstrapMethod};
use crate::classfile::class::{Class, InitState};
use crate::classfile::class::CodeAttribute;
use crate::classfile::class::ConstantPoolInfo;
use crate::classfile::class::ExceptionTable;
use crate::classfile::class::FieldInfo;
use crate::classfile::class::{MethodAccessFlag, MethodInfo};
use crate::common::error::JvmError;
use crate::common::error::Throwable;
use crate::common::param::DataType;
use crate::common::stack_frame::*;
use crate::common::value::StackFrameValue;
use crate::runtime::heap::Heap;
use crate::runtime::metaspace::Metaspace;
use crate::utils::invoke;
use crate::utils::u8c;
use crate::utils::u8c::u8s_to_u16;
use crate::utils::u8c::u8s_to_u32;
use byteorder::{BigEndian, ReadBytesExt};
use linked_hash_map::LinkedHashMap;
use std::collections::HashMap;
use std::env;
use std::fs::File;
use std::io;
use std::io::BufReader;
use std::io::Cursor;
use std::io::Read;
use std::sync::Mutex;
use zip::read::ZipArchive;

// 读一个字段或形参类型，返回尚未消费的描述符。维数在转换为 u8 之前检查。
fn read_type(desc: &str) -> Option<(DataType, &str)> {
    let base = desc.trim_start_matches('[');
    let depth = u8::try_from(desc.len() - base.len()).ok()?;
    let (ty, rest) = if let Some(object) = base.strip_prefix('L') {
        let (name, rest) = object.split_once(';')?;
        if name.contains(['[', '.']) || name.split('/').any(str::is_empty) {
            return None;
        }
        (DataType::Reference(name.to_owned()), rest)
    } else {
        let ty = match base.as_bytes().first()? {
            b'B' => DataType::Byte,
            b'C' => DataType::Char,
            b'D' => DataType::Double,
            b'F' => DataType::Float,
            b'I' => DataType::Int,
            b'J' => DataType::Long,
            b'S' => DataType::Short,
            b'Z' => DataType::Boolean,
            _ => return None,
        };
        (ty, &base[1..])
    };
    if depth == 0 {
        Some((ty, rest))
    } else {
        Some((DataType::Array { element_type: Box::new(ty), depth }, rest))
    }
}

fn parse_descriptor(desc: &str) -> Option<Vec<DataType>> {
    let mut rest = desc.strip_prefix('(')?;
    let mut parameters = Vec::new();
    while !rest.starts_with(')') {
        let (ty, next) = read_type(rest)?;
        parameters.push(ty);
        rest = next;
    }
    let result = &rest[1..];
    if result != "V" && !read_type(result)?.1.is_empty() {
        return None;
    }
    Some(parameters)
}

pub(crate) fn parse_field_descriptor(descriptor: &str) -> Result<DataType, Throwable> {
    match read_type(descriptor) {
        Some((ty, "")) => Ok(ty),
        _ => Err(JvmError::class_format("class", "Invalid field descriptor", None).into()),
    }
}

thread_local! {
    static ARCHIVE_CACHE: Mutex<HashMap<String, ZipArchive<BufReader<std::fs::File>>>> = Mutex::new(HashMap::new());
}

fn read_jar_entry(jar_path: &str, name: &str) -> Option<Vec<u8>> {
    ARCHIVE_CACHE.with(|cache| {
        let mut cache_lock = cache.lock().unwrap();

        // 获取或创建 ZipArchive
        let archive = match cache_lock.entry(jar_path.to_string()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let file = std::fs::File::open(jar_path).ok()?;
                let reader = BufReader::new(file);
                let zip_archive = ZipArchive::new(reader).ok()?;
                entry.insert(zip_archive)
            }
        };

        let mut entry = archive.by_name(name).ok()?;
        let mut buffer = Vec::new();
        entry.read_to_end(&mut buffer).ok()?;
        Some(buffer)
    })
}

pub(crate) fn runtime_jar(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    if path.exists() { return path; }
    let bin = dir.join("bin").join(name);
    if bin.exists() { return bin; }
    env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .filter(|jar| jar.exists()).unwrap_or(bin)
}

// 命令行启动一次只运行一个应用，所有 Java 线程共享相同的入口 JAR。
static APPLICATION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn open_application(path: String) -> Result<String, String> {
    let manifest = read_jar_entry(&path, "META-INF/MANIFEST.MF")
        .ok_or_else(|| format!("-jar 无法读取 {path} 或缺少 META-INF/MANIFEST.MF"))?;
    // 续行的第一个空格不属于属性值。只查主段，忽略各条目的属性。
    let text = String::from_utf8(manifest).map_err(|_| "-jar 清单编码无效")?;
    let text = text.replace("\r\n", "\n").replace('\r', "\n").replace("\n ", "");
    let main = text.lines().take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case("Main-Class"))
        .map(|(_, value)| value.trim().replace('.', "/"))
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("-jar {path} 的清单缺少 Main-Class"))?;
    APPLICATION.set(path).map_err(|_| "-jar 重复设置应用路径")?;
    Ok(main)
}

// 与 sun.misc.Launcher 的资源顺序一致，应用不能覆盖运行库的实现。
pub(crate) fn read_resource(name: &str, source: i64) -> Option<Vec<u8>> {
    match source {
        0 | 1 => {
            let jar = if source == 0 { "rt-mod.jar" } else { "rt.jar" };
            let path = runtime_jar(&env::current_dir().ok()?, jar);
            if source == 0 {
                return read_jar_entry(&path.to_string_lossy(), name);
            }

            // 可选的 Java 8 运行库必须配套使用，不能把不同版本的 JSSE 和 rt.jar 混用。
            let lib = path.parent()?.join("lib");
            let installed = lib.join("rt.jar");
            let full = installed.is_file();
            let rt = if full { installed } else { path };
            if let Some(data) = read_jar_entry(&rt.to_string_lossy(), name) {
                return Some(data);
            }
            let jar = if name.starts_with("javax/crypto/") {
                "jce.jar"
            } else if name.starts_with("com/sun/crypto/") {
                "ext/sunjce_provider.jar"
            } else if full && !name.ends_with(".class") {
                "resources.jar"
            } else if full && (name.starts_with("sun/security/") || name.starts_with("com/sun/net/ssl/")) {
                "jsse.jar"
            } else {
                return None;
            };
            read_jar_entry(&lib.join(jar).to_string_lossy(), name)
        }
        2 => read_jar_entry(APPLICATION.get()?, name),
        _ => None,
    }
}

fn get_class_from_disk(name: &str) -> Result<Vec<u8>, Throwable> {
    let entry = format!("{name}.class");
    (0..3).find_map(|source| read_resource(&entry, source)).ok_or_else(|| {
        JvmError::no_class_def_found(name, format!("Class {name} not found"), None).into()
    })
}

// 只读 class 文件，不注册类或执行静态初始化。
pub(crate) fn read_class_file(name: &String) -> Result<Class, Throwable> {
    parse_class(name, get_class_from_disk(name)?)
}

fn parse_class(name: &String, buffer: Vec<u8>) -> Result<Class, Throwable> {
    if buffer.len() < 24 || !buffer.starts_with(&[0xca, 0xfe, 0xba, 0xbe]) {
        return Err(JvmError::class_format(name, "Invalid class file header", None).into());
    }
    let mut cursor = io::Cursor::new(buffer);
    let mut class: Class = Class::new();
    class.magic = get_magic(&mut cursor);
    class.minor_version = get_minor_version(&mut cursor);
    class.major_version = get_major_version(&mut cursor);
    class.constant_pool_count = get_constant_pool_count(&mut cursor);
    class.constant_pool = read_constant_pool_info(class.constant_pool_count, &mut cursor, name)?;
    class.access_flags = get_access_flag(&mut cursor);
    class.this_class = get_this_class(&mut cursor);
    class.super_class = get_super_class(&mut cursor);
    class.interface_count = get_interface_count(&mut cursor);
    class.interfaces = get_interface(class.interface_count, &mut cursor);
    class.fields_count = get_field_count(&mut cursor);
    class.field_info = get_field(&class.constant_pool, class.fields_count, &mut cursor, name)?;
    class.methods_count = get_method_count(&mut cursor);
    class.method_info = get_method(&class.constant_pool, class.methods_count, &mut cursor)?;
    class.attributes_count = get_attribute_count(&mut cursor);
    class.attribute_info =
        get_attribute(&class.constant_pool, class.attributes_count, &mut cursor)?;
    class.class_name = name.clone();
    Ok(class)
}

/***
 * 类加载
 */
pub fn load_class(
    name: &String,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<Class, Throwable> {
    link_parent(read_class_file(name)?, vm_stack, heap, metaspace)
}

// 运行时生成的类与 JAR 中的类共用解析、父类布局和注册过程。
pub(crate) fn define_class(
    name: &String, bytes: Vec<u8>, stack: &mut Vec<StackFrame>, heap: &mut Heap, space: &mut Metaspace,
) -> Result<(), Throwable> {
    if space.class_map.contains_key(name) {
        return Err(JvmError::class_format(name, "Invalid or duplicate class", None).into());
    }
    let class = parse_class(name, bytes)?;
    if class.class_name_at(class.this_class) != Some(name) || class.super_class == class.this_class {
        return Err(JvmError::class_format(name, "Invalid class name or superclass", None).into());
    }
    let class = link_parent(class, stack, heap, space)?;
    register_class(class, heap, space)?;
    Ok(())
}

fn link_parent(
    mut class: Class, vm_stack: &mut Vec<StackFrame>, heap: &mut Heap, metaspace: &mut Metaspace,
) -> Result<Class, Throwable> {
    let name = &class.class_name;
    if class.super_class != 0x00 {
        let parent = class.class_name_at(class.super_class)
            .ok_or_else(|| JvmError::class_format(name, "Invalid superclass", None))?.clone();
        let super_class = find_class(&parent, vm_stack, heap, metaspace)?;
        class.super_class_id = super_class.id;
        // 子类必须为父类的实例字段预留空间，包括 Throwable 的私有字段。
        class.instance_size = super_class.instance_size;
        class.super_class_name = parent;
    }
    Ok(class)
}

pub fn parse_method_field(
    class: &mut Class,
    method_info_map: &mut HashMap<String, MethodInfo>,
) -> Result<(), Throwable> {
    //补充方法方法参数解析后信息
    for i in 0..class.methods_count {
        let method_info = &mut class.method_info[i as usize];
        method_info.class_name = (class.class_name).clone();
        let descriptor = &class.constant_pool[method_info.descriptor_index as usize];
        match descriptor {
            ConstantPoolInfo::Utf8(str) => {
                let method_name = &class.constant_pool[method_info.name_index as usize];
                match method_name {
                    ConstantPoolInfo::Utf8(name) => {
                        method_info.method_name = name.clone();
                    }
                    _ => {
                        return Err(Throwable::Error(
                            crate::common::error::JvmError::class_format(class.class_name.clone(), "class format error", None),
                        ))
                    }
                }
                method_info.descriptor = str.clone();
                method_info.param = parse_descriptor(str).ok_or_else(|| {
                    JvmError::class_format(&class.class_name, "Invalid method descriptor", None)
                })?;
                let key = format!(
                    "{}{}{}{}{}",
                    method_info.class_name,
                    ".",
                    method_info.method_name,
                    ".",
                    method_info.descriptor
                );
                method_info.class_id = class.id as u32;
                method_info_map.insert(key, method_info.clone());
            }
            _ => {
                 return Err(Throwable::Error(
                            crate::common::error::JvmError::class_format(class.class_name.clone(), "class format error", None),
                        ))
            }
        }
    }

    let mut field_index = 0;
    let mut field_offset = class.instance_size;

    //补充方法方法参数解析后信息
    for (_key, field_info) in class.field_info.iter_mut() {
        field_info.field_index = field_index;
        field_info.offset = field_offset;
        field_index += 1;
        match &field_info.data_type {
            DataType::Array {
                element_type: _,
                depth: _,
            } => {
                field_info.value = StackFrameValue::Null;
                field_offset += 4;
            }
            DataType::Byte => {
                field_info.value = StackFrameValue::Byte(0);
                field_offset += 1;
            }
            DataType::Char => {
                field_info.value = StackFrameValue::Char(0);
                field_offset += 2;
            }
            DataType::Double => {
                field_info.value = StackFrameValue::Double(0.0);
                field_offset += 8;
            }
            DataType::Float => {
                field_info.value = StackFrameValue::Float(0.0);
                field_offset += 4;
            }
            DataType::Int => {
                field_info.value = StackFrameValue::Int(0);
                field_offset += 4;
            }
            DataType::Long => {
                field_info.value = StackFrameValue::Long(0);
                field_offset += 8;
            }
            DataType::Reference(_s) => {
                field_info.value = StackFrameValue::Null;
                field_offset += 4;
            }
            DataType::Short => {
                field_info.value = StackFrameValue::Short(0);
                field_offset += 2;
            }
            DataType::Boolean => {
                field_info.value = StackFrameValue::Boolean(false);
                field_offset += 1;
            }
            DataType::Unknown => {
                 return Err(Throwable::Error(
                            crate::common::error::JvmError::class_format(class.class_name.clone(), "class format error", None),
                        ))
            }
        }
        // 静态字段不占对象空间。
        if field_info.access_flag & 0x0008 != 0 {
            field_offset = field_info.offset;
        }
    }
    class.instance_size = field_offset;
    Ok(())
}

/**
 * 获取魔数
 */
pub fn get_magic(cursor: &mut Cursor<Vec<u8>>) -> u32 {
    cursor.read_u32::<BigEndian>().unwrap()
}

/**
 * 读取一个U32
 */
pub fn read_u32(file: &mut File) -> u32 {
    let mut buffer = [0u8; 4];
    let _ = file.read(&mut buffer);
    u8s_to_u32(&buffer)
}

/**
 * 获取副版本号
 */
pub fn get_minor_version(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

/**
 * 获取主版本号
 */
pub fn get_major_version(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

/**
 * 获取常量池大小
 */

pub fn get_constant_pool_count(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

pub fn get_constant_pool(cnt: u16, file: &mut File) -> Vec<Vec<u8>> {
    let mut ans: Vec<Vec<u8>> = Vec::new();
    let mut i = 1;
    //总数量是cnt - 1;
    while i < cnt {
        let mut buffer = [0u8; 1];
        let _ = file.read(&mut buffer);
        let tag: u8 = buffer[0];
        let mut v: Vec<u8> = Vec::new();
        v.push(tag);
        if tag == 7 {
            let mut buffer = vec![0; 2];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 9 {
            let mut buffer = [0u8; 4];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 10 {
            let mut buffer = [0u8; 4];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 11 {
            let mut buffer = [0u8; 4];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 8 {
            let mut buffer = [0u8; 2];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 3 {
            let mut buffer = [0u8; 4];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 4 {
            let mut buffer = [0u8; 4];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 5 {
            let mut buffer = [0u8; 8];
            let _ = file.read(&mut buffer).unwrap();
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
            i += 1;
        } else if tag == 6 {
            let mut buffer = [0u8; 8];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
            i += 1;
        } else if tag == 12 {
            let mut buffer = [0u8; 4];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 1 {
            let mut buffer = [0u8; 2];
            let _ = file.read(&mut buffer);
            v.push(buffer[0]);
            v.push(buffer[1]);
            let len = u8s_to_u16(&buffer);
            for _j in 0..len {
                let mut buffer = [0u8; 1];
                let _ = file.read(&mut buffer);
                v.push(buffer[0]);
            }
            ans.push(v);
        } else if tag == 15 {
            let mut buffer = [0u8; 3];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 16 {
            let mut buffer = [0u8; 2];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        } else if tag == 18 {
            let mut buffer = [0u8; 4];
            let _ = file.read(&mut buffer);
            for j in 0..buffer.len() {
                v.push(buffer[j]);
            }
            ans.push(v);
        }
        i += 1;
    }
    ans
}

/**
 * 读取一个U16
 */
pub fn read_u16(mut file: &File) -> u16 {
    let mut buffer = [0u8; 2];
    let _ = file.read(&mut buffer);
    u8s_to_u16(&buffer)
}

/**
 * 读取 access_flag
 */
pub fn get_access_flag(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

/**
 * 读取 this_class
 */
pub fn get_this_class(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

/**
 * 读取 super_class
 */
pub fn get_super_class(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

/**
 * 读取 interface_count
 */
pub fn get_interface_count(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

/**
 * 读取 interface
 */
pub fn get_interface(cnt: u16, cursor: &mut Cursor<Vec<u8>>) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for _j in 0..cnt {
        let interface: u16 = cursor.read_u16::<BigEndian>().unwrap();
        v.push(interface);
    }
    v
}

pub fn get_field_count(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

pub fn get_field(
    constant_pool: &Vec<ConstantPoolInfo>,
    cnt: u16,
    cursor: &mut Cursor<Vec<u8>>,
    class_name: &String,
) -> Result<LinkedHashMap<String, FieldInfo>, Throwable> {
    let mut v: LinkedHashMap<String, FieldInfo> = LinkedHashMap::new();
    for _j in 0..cnt {
        let mut f: FieldInfo = FieldInfo {
            access_flag: cursor.read_u16::<BigEndian>().unwrap(),
            name_index: cursor.read_u16::<BigEndian>().unwrap(),
            descriptor_index: cursor.read_u16::<BigEndian>().unwrap(),
            attribute_count: cursor.read_u16::<BigEndian>().unwrap(),
            atrributes: Vec::new(),
            value: StackFrameValue::Null,
            field_name: String::from(""),
            data_type: { DataType::Unknown },
            descriptor: String::from(""),
            field_index: 0,
            offset: 0,
            class_name: class_name.clone(),
        };
        let name_utf8 = &constant_pool[f.name_index as usize];
        let field_name = match name_utf8 {
            ConstantPoolInfo::Utf8(name) => name.clone(),
            _ => {
                return Err(Throwable::Error(
                            crate::common::error::JvmError::class_format(class_name.clone(), "class format error", None),
                        ))
            }
        };
        f.field_name = field_name;

        let descriptor = &constant_pool[f.descriptor_index as usize];
        match descriptor {
            ConstantPoolInfo::Utf8(str) => {
                f.descriptor = str.clone();
                f.data_type = parse_field_descriptor(str)?;
            }
            _ => {
                return Err(Throwable::Error(
                            crate::common::error::JvmError::class_format(class_name.clone(), "class format error", None),
                        ))
            }
        }

        f.atrributes = get_attribute(constant_pool, f.attribute_count, cursor)?;
        v.insert(f.field_name.clone(), f);
    }
    Ok(v)
}

pub fn get_method_count(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

pub fn get_method(
    constant_pool: &Vec<ConstantPoolInfo>,
    cnt: u16,
    cursor: &mut Cursor<Vec<u8>>,
) -> Result<Vec<MethodInfo>, Throwable> {
    let mut v: Vec<MethodInfo> = Vec::new();
    for _j in 0..cnt {
        let mut m: MethodInfo = MethodInfo {
            access_flag: cursor.read_u16::<BigEndian>().unwrap(),
            name_index: cursor.read_u16::<BigEndian>().unwrap(),
            descriptor_index: cursor.read_u16::<BigEndian>().unwrap(),
            attributes_count: cursor.read_u16::<BigEndian>().unwrap(),
            attributes: Vec::new(),
            param: Vec::new(),
            class_name: String::new(),
            method_name: String::new(),
            descriptor: String::new(),
            class_id: 0,
        };
        m.attributes = get_attribute(constant_pool, m.attributes_count, cursor)?;
        v.push(m);
    }
    Ok(v)
}

pub fn get_attribute_count(cursor: &mut Cursor<Vec<u8>>) -> u16 {
    cursor.read_u16::<BigEndian>().unwrap()
}

// Code 的嵌套属性在异常表之后。没有调试信息时保留空行号表。
fn line_numbers(mut data: &[u8], pool: &[ConstantPoolInfo]) -> Result<Vec<(u16, u16)>, Throwable> {
    let invalid = || JvmError::class_format("class", "Invalid Code attribute", None);
    let count = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
    let mut lines = Vec::new();
    for _ in 0..count {
        let index = data.read_u16::<BigEndian>().map_err(|_| invalid())? as usize;
        let len = data.read_u32::<BigEndian>().map_err(|_| invalid())? as usize;
        let mut body = data.get(..len).ok_or_else(invalid)?;
        data = &data[len..];
        if matches!(pool.get(index), Some(ConstantPoolInfo::Utf8(name)) if name == "LineNumberTable") {
            let n = body.read_u16::<BigEndian>().map_err(|_| invalid())?;
            for _ in 0..n {
                let pc = body.read_u16::<BigEndian>().map_err(|_| invalid())?;
                let line = body.read_u16::<BigEndian>().map_err(|_| invalid())?;
                lines.push((pc, line));
            }
        }
    }
    lines.sort_unstable_by_key(|&(pc, _)| pc);
    Ok(lines)
}

// 每一项包含引导方法的 MethodHandle 索引及其静态参数的常量池索引。
fn bootstrap_methods(bytes: &[u8]) -> Result<AttributeInfo, Throwable> {
    let invalid = || JvmError::class_format("class", "Invalid BootstrapMethods", None);
    let mut data = bytes;
    let mut next = || data.read_u16::<BigEndian>().map_err(|_| invalid());
    let mut methods = Vec::new();
    for _ in 0..next()? {
        let handle = next()?;
        let mut arguments = Vec::new();
        for _ in 0..next()? {
            arguments.push(next()?);
        }
        methods.push(BootstrapMethod { handle, arguments });
    }
    if !data.is_empty() {
        return Err(invalid().into());
    }
    Ok(AttributeInfo::BootstrapMethods(methods))
}

pub fn get_attribute(
    constant_pool: &Vec<ConstantPoolInfo>,
    cnt: u16,
    cursor: &mut Cursor<Vec<u8>>,
) -> Result<Vec<AttributeInfo>, Throwable> {
    let mut ans: Vec<AttributeInfo> = Vec::new();
    for _i in 0..cnt {
        let invalid = || JvmError::class_format("class", "Invalid attribute", None);
        let attribute_name_index = cursor.read_u16::<BigEndian>().map_err(|_| invalid())?;
        let attribute_length = cursor.read_u32::<BigEndian>().map_err(|_| invalid())?;
        if cursor.position() + u64::from(attribute_length) > cursor.get_ref().len() as u64 {
            return Err(invalid().into());
        }
        let mut attr_info = vec![0; attribute_length as usize];
        cursor.read_exact(&mut attr_info).map_err(|_| invalid())?;
        let mut index: usize = 0;
        let cons = constant_pool.get(attribute_name_index as usize).ok_or_else(invalid)?;
        match cons {
            ConstantPoolInfo::Utf8(attr_name) => {
                if matches!(attr_name.as_str(), "InnerClasses" | "EnclosingMethod" | "Signature" | "RuntimeVisibleAnnotations" | "RuntimeVisibleParameterAnnotations" | "AnnotationDefault" | "MethodParameters") {
                    ans.push(AttributeInfo::Reflection(attr_name.clone(), attr_info));
                } else if attr_name == "BootstrapMethods" {
                    if ans.iter().any(|a| matches!(a, AttributeInfo::BootstrapMethods(_))) {
                        return Err(invalid().into());
                    }
                    ans.push(bootstrap_methods(&attr_info)?);
                } else if attr_name == "SourceFile" {
                    if attr_info.len() != 2 {
                        return Err(JvmError::class_format("class", "Invalid SourceFile length", None).into());
                    }
                    let idx = u8s_to_u16(&attr_info) as usize;
                    let Some(ConstantPoolInfo::Utf8(name)) = constant_pool.get(idx) else {
                        return Err(JvmError::class_format("class", "Invalid SourceFile index", None).into());
                    };
                    ans.push(AttributeInfo::SourceFile(name.clone()));
                } else if attr_name == "Exceptions" {
                    // throws 声明使用 CONSTANT_Class 索引，与 Code 内的异常处理表相互独立。
                    if attr_info.len() < 2 || attr_info.len() != 2 + 2 * u8s_to_u16(&attr_info[..2]) as usize {
                        return Err(JvmError::class_format("class", "Invalid Exceptions length", None).into());
                    }
                    let indices = attr_info[2..].chunks_exact(2).map(u8s_to_u16).collect();
                    ans.push(AttributeInfo::Exceptions(indices));
                } else if "Code" == attr_name {
                    let max_stack = u8s_to_u16(&attr_info[0..2]);
                    let max_locals: u16 = u8s_to_u16(&attr_info[2..4]);
                    let code_length: u32 = u8s_to_u32(&attr_info[4..8]);
                    index += 8;
                    let mut code: Vec<u8> = Vec::new();
                    for i in index..index + code_length as usize {
                        code.push(attr_info[i]);
                    }
                    index += code_length as usize;
                    let exception_table_length = u8s_to_u16(&attr_info[index..index + 2]);
                    let mut exception_table = Vec::new();
                    index += 2;
                    for _i in 0..exception_table_length {
                        let start_pc = u8s_to_u16(&attr_info[index..index + 2]);
                        index += 2;
                        let end_pc = u8s_to_u16(&attr_info[index..index + 2]);
                        index += 2;
                        let handler_pc = u8s_to_u16(&attr_info[index..index + 2]);
                        index += 2;
                        let catch_type = u8s_to_u16(&attr_info[index..index + 2]);
                        index += 2;
                        exception_table.push(ExceptionTable::new(
                            start_pc, end_pc, handler_pc, catch_type,
                        ));
                    }
                    let mut code = CodeAttribute::new(
                        max_stack,
                        max_locals,
                        code_length,
                        code,
                        exception_table_length,
                        exception_table,
                    );
                    code.line_numbers = line_numbers(&attr_info[index..], constant_pool)?;
                    ans.push(AttributeInfo::Code(code));
                }
            }
            _ => {
                 return Err(Throwable::Error(
                            crate::common::error::JvmError::class_format("class".to_string(), "class format error", None),
                        ))
            }
        }
    }
    Ok(ans)
}

fn read_constant_pool_info<R: Read>(
    constant_pool_count: u16,
    reader: &mut R,
    class_name: &String,
) -> Result<Vec<ConstantPoolInfo>, Throwable> {
    let mut constant_pool = Vec::new();
    constant_pool.push(ConstantPoolInfo::Utf8(String::from("")));
    let mut index = 1;
    while index <= constant_pool_count - 1 {
        let tag = reader.read_u8().expect("Failed to read constant tag");
        match tag {
            1 => {
                let length = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read UTF-8 length");
                let mut data = vec![0; length as usize];
                reader
                    .read_exact(&mut data)
                    .expect("Failed to read UTF-8 data");
                let s = u8c::decode_java_mutf8(&data);
                constant_pool.push(ConstantPoolInfo::Utf8(s));
                index += 1;
            }
            3 => {
                constant_pool.push(ConstantPoolInfo::Integer(
                    reader
                        .read_i32::<BigEndian>()
                        .expect("Failed to read integer"),
                ));
                index += 1;
            }
            4 => {
                constant_pool.push(ConstantPoolInfo::Float(
                    reader
                        .read_f32::<BigEndian>()
                        .expect("Failed to read float"),
                ));
                index += 1;
            }
            5 => {
                constant_pool.push(ConstantPoolInfo::Long(
                    reader.read_i64::<BigEndian>().expect("Failed to read long"),
                ));
                constant_pool.push(ConstantPoolInfo::Integer(0));
                index += 2;
            }
            6 => {
                constant_pool.push(ConstantPoolInfo::Double(
                    reader
                        .read_f64::<BigEndian>()
                        .expect("Failed to read double"),
                ));
                constant_pool.push(ConstantPoolInfo::Integer(0));
                index += 2;
            }
            7 => {
                constant_pool.push(ConstantPoolInfo::Class(
                    reader
                        .read_u16::<BigEndian>()
                        .expect("Failed to read class index"),
                ));
                index += 1;
            }
            8 => {
                constant_pool.push(ConstantPoolInfo::String(
                    reader
                        .read_u16::<BigEndian>()
                        .expect("Failed to read string index"),
                ));
                index += 1;
            }
            9 => {
                let class_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read fieldref class index");
                let name_and_type_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read fieldref name and type index");
                constant_pool.push(ConstantPoolInfo::Fieldref(class_index, name_and_type_index));
                index += 1;
            }
            10 => {
                let class_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read methodref class index");
                let name_and_type_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read methodref name and type index");
                constant_pool.push(ConstantPoolInfo::Methodref(
                    class_index,
                    name_and_type_index,
                ));
                index += 1;
            }
            11 => {
                let class_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read interface methodref class index");
                let name_and_type_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read interface methodref name and type index");
                constant_pool.push(ConstantPoolInfo::InterfaceMethodref(
                    class_index,
                    name_and_type_index,
                ));
                index += 1;
            }
            12 => {
                let name_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read name and type name index");
                let descriptor_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read name and type descriptor index");
                constant_pool.push(ConstantPoolInfo::NameAndType(name_index, descriptor_index));
                index += 1;
            }
            15 => {
                let reference_kind = reader
                    .read_u8()
                    .expect("Failed to read method handle reference kind");
                let reference_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read method handle reference index");
                constant_pool.push(ConstantPoolInfo::MethodHandle(
                    reference_kind,
                    reference_index,
                ));
                index += 1;
            }
            16 => {
                constant_pool.push(ConstantPoolInfo::MethodType(
                    reader
                        .read_u16::<BigEndian>()
                        .expect("Failed to read method type descriptor index"),
                ));
                index += 1;
            }
            18 => {
                let bootstrap_method_attr_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read invoke dynamic bootstrap method attribute index");
                let name_and_type_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read invoke dynamic name and type index");
                constant_pool.push(ConstantPoolInfo::InvokeDynamic(
                    bootstrap_method_attr_index,
                    name_and_type_index,
                ));
                index += 1;
            }
            19 => {
                constant_pool.push(ConstantPoolInfo::Module(
                    reader
                        .read_u16::<BigEndian>()
                        .expect("Failed to read module index"),
                ));
                index += 1;
            }
            20 => {
                constant_pool.push(ConstantPoolInfo::Package(
                    reader
                        .read_u16::<BigEndian>()
                        .expect("Failed to read package index"),
                ));
                index += 1;
            }
            21 => {
                let method_handle_reference_kind = reader
                    .read_u8()
                    .expect("Failed to read method handle reference kind");
                let method_handle_reference_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read method handle reference index");
                constant_pool.push(ConstantPoolInfo::MethodPointer(
                    method_handle_reference_kind,
                    method_handle_reference_index,
                ));
                index += 1;
            }
            22 => {
                let invoke_static_dynamic_name_and_type_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read invoke static dynamic name and type index");
                let invoke_static_dynamic_bootstrap_method_attr_index =
                    reader.read_u16::<BigEndian>().expect(
                        "Failed to read invoke static dynamic bootstrap method attribute index",
                    );
                constant_pool.push(ConstantPoolInfo::InvokeStaticDynamic(
                    invoke_static_dynamic_bootstrap_method_attr_index,
                    invoke_static_dynamic_name_and_type_index,
                ));
                index += 1;
            }
            23 => {
                let bootstrap_method_attr_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read bootstrap method attribute index");
                let name_and_type_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read bootstrap method name and type index");
                constant_pool.push(ConstantPoolInfo::BootstrapMethod(
                    bootstrap_method_attr_index,
                    name_and_type_index,
                ));
                index += 1;
            }
            24 => {
                let method_type_reference_index = reader
                    .read_u16::<BigEndian>()
                    .expect("Failed to read method type reference index");
                constant_pool.push(ConstantPoolInfo::MethodTypeReference(
                    method_type_reference_index,
                ));
                index += 1;
            }
            // 添加更多常量类型的处理
            _ => {
                return Err(Throwable::Error(
                            crate::common::error::JvmError::class_format(class_name.clone(), "class format error", None),
                        ))
            }
        }
        //index += 1;
        // constant_pool_count -= 1;
    }

    Ok(constant_pool)
}

// 只加载并缓存类信息。查字段、查方法、读反射信息都不执行 Java 代码。
pub fn find_class<'a>(
    class_name: &String,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &'a mut Metaspace,
) -> Result<&'a mut Class, Throwable> {
    if let Some(&id) = metaspace.class_map.get(class_name) {
        return Ok(&mut metaspace.classes[id]);
    }

    let class = load_class(class_name, vm_stack, heap, metaspace)?;
    let id = register_class(class, heap, metaspace)?;
    Ok(&mut metaspace.classes[id])
}

// 普通 class 文件和 invokedynamic 生成的类共用字段布局、方法表和 GC 注册。
pub(crate) fn register_class(
    mut class: Class,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<usize, Throwable> {
    let id = metaspace.classes.len();
    class.id = id;
    parse_method_field(&mut class, &mut metaspace.method_area)?;
    heap.register_class(&class);
    metaspace.class_map.insert(class.class_name.clone(), id);
    metaspace.classes.push(class);
    Ok(id)
}

// new、访问静态字段、调用静态方法时才主动初始化声明类。
pub fn init_class<'a>(
    class_name: &String,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &'a mut Metaspace,
) -> Result<&'a mut Class, Throwable> {
    let class = find_class(class_name, vm_stack, heap, metaspace)?;
    let id = class.id;
    match class.init_state {
        // 当前执行 <clinit> 时仍持有 Vm 锁，只有本线程能递归进入。
        InitState::Initialized | InitState::Initializing => return Ok(&mut metaspace.classes[id]),
        InitState::Failed => {
            return Err(JvmError::no_class_def_found(class_name, "Could not initialize class", None).into());
        }
        InitState::Loaded => class.init_state = InitState::Initializing,
    }

    // 先标记再初始化父类，父类的静态代码也可能访问当前类。
    let result = run_clinit(class_name, vm_stack, heap, metaspace);
    if let Err(error) = result {
        metaspace.classes[id].init_state = InitState::Failed;
        return Err(error);
    }
    metaspace.classes[id].init_state = InitState::Initialized;
    Ok(&mut metaspace.classes[id])
}

fn run_clinit(
    class_name: &String,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let class = &metaspace.classes[metaspace.class_map[class_name]];
    if class.access_flags & 0x0200 == 0 && !class.super_class_name.is_empty() {
        let parent = class.super_class_name.clone();
        let id = class.id;
        init_class(&parent, vm_stack, heap, metaspace)?;
        init_default_interfaces(id, vm_stack, heap, metaspace)?;
    }

    let thread_object = vm_stack.last()
        .map_or_else(|| metaspace.threads.main_id(), |frame| frame.thread_object);
    match invoke::invoke(class_name, "<clinit>".into(), thread_object, heap, metaspace) {
        Err(Throwable::JavaObject(id)) => crate::exception::initialization_error(id, vm_stack, heap, metaspace),
        result => result,
    }
}

// Java 8 初始化一个类时，按父接口优先的顺序初始化声明了 default 方法的接口。
// 直接使用一个接口的静态成员时，不会连带初始化它的父接口。
fn init_default_interfaces(
    id: usize,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    for name in metaspace.classes[id].interface_names() {
        let interface = find_class(&name, vm_stack, heap, metaspace)?;
        let has_default = interface.method_info.iter().any(|method| {
            !MethodAccessFlag::Static.is_set(method.access_flag)
                && !MethodAccessFlag::Abstract.is_set(method.access_flag)
                && !MethodAccessFlag::Private.is_set(method.access_flag)
        });
        init_default_interfaces(interface.id, vm_stack, heap, metaspace)?;
        if has_default {
            init_class(&name, vm_stack, heap, metaspace)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod descriptor_tests {
    use super::*;

    #[test]
    fn truncated_or_oversized_types_are_rejected() {
        for name in ["", "[", "[[", "L", "L;", "[Lmissing", "[V", "II", "V"] {
            assert!(matches!(
                parse_field_descriptor(name),
                Err(Throwable::Error(JvmError::ClassFormatError { .. }))
            ));
        }
        assert!(parse_field_descriptor(&format!("{}I", "[".repeat(255))).is_ok());
        assert!(parse_field_descriptor(&format!("{}I", "[".repeat(256))).is_err());
        for method in ["", "(I", "([", "(Lfoo)V", "(V)V", "()VZ", "()"] {
            assert!(parse_descriptor(method).is_none());
        }
    }

    #[test]
    fn method_parameters_preserve_unicode_names_and_array_depth() {
        assert_eq!(
            parse_descriptor("(I[[Ltest/名字;J)[I"),
            Some(vec![
                DataType::Int,
                DataType::Array {
                    element_type: Box::new(DataType::Reference("test/名字".into())),
                    depth: 2,
                },
                DataType::Long,
            ])
        );
    }
}
