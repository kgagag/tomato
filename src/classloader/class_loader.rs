use super::{
    boot_jar,
    loader::{self, Loader},
};
use crate::classfile::class::CodeAttribute;
use crate::classfile::class::ConstantPoolInfo;
use crate::classfile::class::ExceptionTable;
use crate::classfile::class::FieldInfo;
use crate::classfile::class::{AttributeInfo, BootstrapMethod};
use crate::classfile::class::{Class, InitState};
use crate::classfile::class::{FieldAccessFlag, MethodAccessFlag, MethodIndex, MethodInfo};
use crate::classloader::zip_reader::{LocalArchive, ZipReader};
use crate::common::error::{ClassChangeType, JvmError, Throwable};
use crate::common::param::DataType;
use crate::common::stack_frame::*;
use crate::common::value::StackFrameValue;
use crate::interpreter::instructions::access::check_class;
use crate::runtime::heap::{Heap, OBJECT_HEADER_SIZE};
use crate::runtime::metaspace::Metaspace;
use crate::utils::invoke;
use crate::utils::u8c;
use crate::utils::u8c::u8s_to_u16;
use byteorder::{BigEndian, ReadBytesExt};
use linked_hash_map::LinkedHashMap;
use std::collections::HashMap;
use std::env;
use std::io;
use std::io::Cursor;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use zip::read::ZipArchive;

// 读一个字段或形参类型，返回尚未消费的描述符。维数在转换为 u8 之前检查。
pub(super) fn read_type(desc: &str) -> Option<(DataType, &str)> {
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
        Some((
            DataType::Array {
                element_type: Box::new(ty),
                depth,
            },
            rest,
        ))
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
    parameters.shrink_to_fit();
    Some(parameters)
}

pub(crate) fn parse_field_descriptor(descriptor: &str) -> Result<DataType, Throwable> {
    match read_type(descriptor) {
        Some((ty, "")) => Ok(ty),
        _ => Err(JvmError::class_format("class", "Invalid field descriptor", None).into()),
    }
}

thread_local! {
    static ARCHIVE_CACHE: std::cell::RefCell<HashMap<String, LocalArchive>> = Default::default();
}

fn with_archive<T>(
    jar_path: &str,
    read: impl FnOnce(&mut ZipArchive<ZipReader>) -> Option<T>,
) -> Option<T> {
    ARCHIVE_CACHE.with_borrow_mut(|cache| {
        let archive = match cache.get_mut(jar_path) {
            Some(archive) => archive,
            None => cache
                .entry(jar_path.to_owned())
                .or_insert(LocalArchive::open(jar_path)?),
        };
        read(&mut archive.reader)
    })
}

pub(super) fn read_jar_entry(jar_path: &str, name: &str) -> Option<Vec<u8>> {
    with_archive(jar_path, |archive| {
        let mut entry = archive.by_name(name).ok()?;
        let mut buffer = Vec::new();
        entry.read_to_end(&mut buffer).ok()?;
        Some(buffer)
    })
}

pub(crate) fn runtime_jar(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    if path.exists() {
        return path;
    }
    let bin = dir.join("bin").join(name);
    if bin.exists() {
        return bin;
    }
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .filter(|jar| jar.exists())
        .unwrap_or(bin)
}

// 命令行启动一次只运行一个应用，所有 Java 线程共享相同的入口 JAR。
enum Application {
    Jar(PathBuf),
    Boot(boot_jar::BootJar),
}
static APPLICATION: OnceLock<Application> = OnceLock::new();

pub fn open_application(path: String) -> Result<(String, Option<boot_jar::Directory>), String> {
    // 启动失败不缓存旧文件，允许调用者替换同名 JAR 后重试。
    let mut archive = LocalArchive::open(&path).ok_or_else(|| format!("-jar 无法打开 {path}"))?;
    let text = boot_jar::metadata(&mut archive.reader, "META-INF/MANIFEST.MF")
        .map_err(|e| format!("-jar {path} META-INF/MANIFEST.MF: {e}"))?;
    // 续行的第一个空格不属于属性值。只查主段，忽略各条目的属性。
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace("\n ", "");
    let attribute = |name: &str| {
        text.lines()
            .take_while(|line| !line.is_empty())
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().replace('.', "/"))
            .filter(|name| !name.is_empty())
    };
    let main =
        attribute("Main-Class").ok_or_else(|| format!("-jar {path} 的清单缺少 Main-Class"))?;
    let (application, main, dir) = if main == "org/springframework/boot/loader/JarLauncher" {
        let start = attribute("Start-Class")
            .ok_or_else(|| format!("-jar {path} 的清单缺少 Start-Class"))?;
        let (app, dir) = boot_jar::unpack(&path, &mut archive.reader)
            .map_err(|e| format!("-jar {path}: {e}"))?;
        (Application::Boot(app), start, Some(dir))
    } else {
        (Application::Jar(PathBuf::from(&path)), main, None)
    };
    APPLICATION
        .set(application)
        .map_err(|_| "-jar 重复设置应用路径")?;
    if dir.is_none() {
        ARCHIVE_CACHE.with_borrow_mut(|cache| cache.insert(path, archive));
    }
    Ok((main, dir))
}

// -jar 模式只加载指定应用。直接指定类名时，默认用项目的测试包。
pub(crate) fn application_paths(dir: &Path) -> Vec<PathBuf> {
    match APPLICATION.get() {
        Some(Application::Boot(app)) => app.paths.clone(),
        Some(Application::Jar(path)) => vec![dir.join(path)],
        None => vec![runtime_jar(dir, "tomato-tests.jar")],
    }
}

// VM 和 JDK 的 URLClassLoader 共用同一份启动类路径。不能混用两个版本的 rt.jar。
pub(crate) fn boot_jars(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let rt = runtime_jar(dir, "rt.jar");
    let lib = rt.parent().unwrap_or(dir).join("lib");
    let installed = lib.join("rt.jar");
    let mut jars = vec![if installed.is_file() { installed } else { rt }];
    for name in [
        "jce.jar",
        "jsse.jar",
        "resources.jar",
        "charsets.jar",
        "ext/sunjce_provider.jar",
        "ext/bcprov.jar",
    ] {
        let jar = lib.join(name);
        if jar.is_file() {
            jars.push(jar);
        }
    }
    jars
}

// 创建 Class 镜像只需知道定义加载器，不必再解压一次 class 文件。
pub(crate) fn bootstrap_jar(name: &str) -> Option<std::path::PathBuf> {
    let dir = env::current_dir().ok()?;
    let entry = format!("{name}.class");
    boot_jars(&dir).into_iter().find(|path| {
        with_archive(&path.to_string_lossy(), |jar| jar.index_for_name(&entry)).is_some()
    })
}

pub(crate) fn package_source(package: &str) -> Option<String> {
    let dir = env::current_dir().ok()?;
    let mut paths = boot_jars(&dir);
    paths.extend(application_paths(&dir));
    for path in paths {
        let name = path.to_string_lossy();
        if path.is_dir() {
            if boot_jar::valid_path(package)
                && std::fs::read_dir(path.join(package)).is_ok_and(|mut files| {
                    files.any(|f| {
                        f.is_ok_and(|f| f.path().extension().is_some_and(|ext| ext == "class"))
                    })
                })
            {
                return Some(name.into_owned());
            }
            continue;
        }
        let found = with_archive(&name, |jar| {
            jar.file_names()
                .find(|entry| {
                    entry
                        .strip_prefix(package)
                        .is_some_and(|class| class.ends_with(".class") && !class.contains('/'))
                })
                .map(|_| ())
        });
        if found.is_some() {
            return Some(name.into_owned());
        }
    }
    None
}

fn get_class_from_disk(name: &str) -> Result<(Vec<u8>, Loader), Throwable> {
    let entry = format!("{name}.class");
    let boot = bootstrap_jar(name);
    let loader = if boot.is_some() {
        Loader::Bootstrap
    } else {
        Loader::Application
    };
    let bytes = if let Some(path) = boot {
        read_jar_entry(&path.to_string_lossy(), &entry)
    } else if name.starts_with("java/") {
        None
    } else {
        match APPLICATION.get() {
            Some(Application::Boot(app)) => app.read_class(&entry),
            Some(Application::Jar(path)) => read_jar_entry(&path.to_string_lossy(), &entry),
            None => env::current_dir().ok().and_then(|dir| {
                read_jar_entry(
                    &runtime_jar(&dir, "tomato-tests.jar").to_string_lossy(),
                    &entry,
                )
            }),
        }
    };
    bytes.map(|bytes| (bytes, loader)).ok_or_else(|| {
        JvmError::no_class_def_found(name, format!("Class {name} not found"), None).into()
    })
}

// 只读 class 文件，不注册类或执行静态初始化。
pub(crate) fn read_class_file(name: &String) -> Result<Class, Throwable> {
    let (bytes, loader) = get_class_from_disk(name)?;
    let mut class = parse_class(name, bytes)?;
    class.loader = loader;
    Ok(class)
}

fn parse_class(name: &String, buffer: Vec<u8>) -> Result<Class, Throwable> {
    let mut cursor = Cursor::new(buffer);
    read_class(name, &mut cursor).map_err(|mut error| {
        if let Throwable::Error(JvmError::ClassFormatError {
            class_name, offset, ..
        }) = &mut error
        {
            class_name.clone_from(name);
            offset.get_or_insert(cursor.position() as u32);
        }
        error
    })
}

fn read_class(name: &String, cursor: &mut Cursor<Vec<u8>>) -> Result<Class, Throwable> {
    let mut class = Class::new();
    class.magic = cursor
        .read_u32::<BigEndian>()
        .map_err(|_| JvmError::class_format(name, "Missing class file header", Some(0)))?;
    if class.magic != 0xcafebabe {
        return Err(JvmError::class_format(name, "Invalid class file header", Some(0)).into());
    }
    class.minor_version = read_u16(cursor, name)?;
    class.major_version = read_u16(cursor, name)?;
    class.constant_pool_count = read_u16(cursor, name)?;
    class.constant_pool =
        read_constant_pool_info(class.constant_pool_count, class.major_version, cursor, name)?;
    class.access_flags = read_u16(cursor, name)?;
    class.this_class = read_u16(cursor, name)?;
    class.super_class = read_u16(cursor, name)?;
    let owner = class
        .class_name_at(class.this_class)
        .ok_or_else(|| JvmError::class_format(name, "Invalid this_class", None))?;
    // defineClass(null, ...) 可以省略请求名。其余入口都必须与 this_class 一致。
    if !name.is_empty() && name != owner {
        return Err(
            JvmError::no_class_def_found(name, format!("Wrong name: {owner}"), None).into(),
        );
    }
    class.class_name = owner.clone();
    if (class.super_class == 0) != (class.class_name == "java/lang/Object") {
        return Err(JvmError::class_format(name, "Only Object has no superclass", None).into());
    }
    if class.super_class != 0 {
        let parent = class
            .class_name_at(class.super_class)
            .ok_or_else(|| JvmError::class_format(name, "Invalid superclass", None))?;
        if parent == &class.class_name {
            return Err(JvmError::class_format(name, "Class extends itself", None).into());
        }
        if class.is_interface() && parent != "java/lang/Object" {
            return Err(
                JvmError::class_format(name, "Interface superclass must be Object", None).into(),
            );
        }
    }
    class.interface_count = read_u16(cursor, name)?;
    for _ in 0..class.interface_count {
        let index = read_u16(cursor, name)?;
        if class.class_name_at(index).is_none() {
            return Err(JvmError::class_format(name, "Invalid interface", None).into());
        }
        class.interfaces.push(index);
    }
    class.fields_count = read_u16(cursor, name)?;
    class.field_info = get_field(
        &class.constant_pool,
        class.fields_count,
        cursor,
        &class.class_name,
    )?;
    class.methods_count = read_u16(cursor, name)?;
    class.method_info = get_method(&class.constant_pool, class.methods_count, cursor, name)?;
    class.attributes_count = read_u16(cursor, name)?;
    class.attribute_info = get_attribute(&class.constant_pool, class.attributes_count, cursor)?;
    if cursor.position() != cursor.get_ref().len() as u64 {
        return Err(JvmError::class_format(
            name,
            "Extra bytes after class",
            Some(cursor.position() as u32),
        )
        .into());
    }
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
    link_class(read_class_file(name)?, vm_stack, heap, metaspace)
}

pub(crate) struct Definition {
    pub loader: Loader,
    pub protection_domain: Option<u32>,
    pub serialization: bool,
}

// 运行时生成的类与 JAR 中的类共用解析、父类布局和注册过程。
pub(crate) fn define_class(
    name: &String,
    bytes: Vec<u8>,
    definition: Definition,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<usize, Throwable> {
    let Definition {
        loader,
        protection_domain,
        serialization,
    } = definition;
    let mut class = parse_class(name, bytes)?;
    class.protection_domain = protection_domain;
    let actual = &class.class_name;
    if loader != Loader::Bootstrap && actual.starts_with("java/") {
        return Err(crate::common::error::Exception::SecurityException(format!(
            "Prohibited package: {actual}"
        ))
        .into());
    }
    if space.loaded(loader, actual).is_some() {
        return Err(JvmError::LinkageError(format!("Duplicate definition of {actual}")).into());
    }
    class.loader = loader;
    class.serialization_accessor = serialization
        && class
            .class_name_at(class.super_class)
            .is_some_and(|name| name == "sun/reflect/SerializationConstructorAccessorImpl");
    let class = link_class(class, stack, heap, space)?;
    publish_class(class, heap, space, true)
}

// 父类和接口都可能递归加载，普通 JAR 和自定义加载器共用循环检测。
fn link_class(
    class: Class,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<Class, Throwable> {
    let key = (class.loader, class.class_name.clone());
    if space.linking.contains(&key) {
        return Err(JvmError::ClassCircularityError(key.1).into());
    }
    space.linking.push(key);
    let linked = link_parent(class, stack, heap, space);
    space.linking.pop();
    linked
}

fn link_parent(
    mut class: Class,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<Class, Throwable> {
    let incompatible = |change_type, message| JvmError::IncompatibleClassChangeError {
        class_name: class.class_name.clone(),
        change_type,
        message,
    };
    if class.super_class != 0x00 {
        let parent = class
            .class_name_at(class.super_class)
            .ok_or_else(|| JvmError::class_format(&class.class_name, "Invalid superclass", None))?
            .clone();
        let id = loader::resolve(class.loader, &parent, vm_stack, heap, metaspace)?;
        let super_class = &metaspace.classes[id];
        if !class.serialization_accessor {
            check_class(&class, super_class)?;
        }
        if super_class.is_interface() {
            return Err(incompatible(
                ClassChangeType::ClassToInterface,
                format!("Superclass {parent} is an interface"),
            )
            .into());
        }
        if super_class.is_final() {
            return Err(incompatible(
                ClassChangeType::HierarchyChanged,
                format!("Cannot inherit from final class {parent}"),
            )
            .into());
        }
        class.super_class_id = super_class.id;
        class.has_finalizer = super_class.has_finalizer;
        // 子类必须为父类的实例字段预留空间，包括 Throwable 的私有字段。
        class.instance_size = super_class.instance_size;
        class.wide_offsets.clone_from(&super_class.wide_offsets);
        class.super_class_name = parent;
    }
    for name in class.interface_names() {
        let id = loader::resolve(class.loader, &name, vm_stack, heap, metaspace)?;
        let interface = &metaspace.classes[id];
        check_class(&class, interface)?;
        if !interface.is_interface() {
            return Err(incompatible(
                ClassChangeType::InterfaceToClass,
                format!("{name} is not an interface"),
            )
            .into());
        }
    }
    Ok(class)
}

pub fn parse_method_field(
    class: &mut Class,
    method_info_map: &mut HashMap<String, MethodIndex>,
) -> Result<(), Throwable> {
    // 验证完全部方法再写入方法表，避免类解析失败后留下部分方法。
    for (slot, method) in class.method_info.iter_mut().enumerate() {
        let name = utf8(&class.constant_pool, method.name_index, &class.class_name)?;
        let descriptor = utf8(
            &class.constant_pool,
            method.descriptor_index,
            &class.class_name,
        )?;
        method.param = parse_descriptor(descriptor).ok_or_else(|| {
            JvmError::class_format(&class.class_name, "Invalid method descriptor", None)
        })?;
        // 只为真正需要执行 finalize 的类登记对象。Object 和 Enum 的空实现不入队。
        if name == "finalize"
            && descriptor == "()V"
            && !MethodAccessFlag::Static.is_set(method.access_flag)
            && !MethodAccessFlag::Private.is_set(method.access_flag)
        {
            class.has_finalizer = !method
                .attributes
                .iter()
                .any(|a| matches!(a, AttributeInfo::Code(c) if c.body.code.as_slice() == [0xb1]));
        }
        // 实例方法的 this 占一槽，long 和 double 各占两槽。
        let mut slots = usize::from(!MethodAccessFlag::Static.is_set(method.access_flag));
        for param in &method.param {
            slots += if matches!(param, DataType::Long | DataType::Double) {
                2
            } else {
                1
            };
        }
        if method
            .attributes
            .iter()
            .any(|a| matches!(a, AttributeInfo::Code(c) if usize::from(c.max_locals) < slots))
        {
            return Err(JvmError::class_format(
                &class.class_name,
                "Not enough local slots for arguments",
                None,
            )
            .into());
        }
        method.class_id = class.id as u32;
        method.method_id = slot as u16;
        // Native 和抽象方法没有 Code，仍然需要名称和描述符。
        let body = method
            .attributes
            .iter_mut()
            .find_map(|a| match a {
                AttributeInfo::Code(code) => Some(&mut code.body),
                _ => None,
            })
            .unwrap_or(&mut method.body);
        let info = std::sync::Arc::make_mut(body);
        info.class_name = class.class_name.clone();
        info.method_name = name.to_owned();
        info.descriptor = descriptor.to_owned();
        method.body = body.clone();
    }

    // 声明顺序和反射编号保持不变，只有实例内的存放位置按宽度排列。
    let mut groups: [std::collections::VecDeque<&mut FieldInfo>; 4] = Default::default();
    for (index, (_, field)) in class.field_info.iter_mut().enumerate() {
        field.field_index = index as u16;

        let (value, width): (_, u32) = match &field.data_type {
            DataType::Array { .. } | DataType::Reference(_) => (StackFrameValue::Null, 4),
            DataType::Byte => (StackFrameValue::Byte(0), 1),
            DataType::Char => (StackFrameValue::Char(0), 2),
            DataType::Double => (StackFrameValue::Double(0.0), 8),
            DataType::Float => (StackFrameValue::Float(0.0), 4),
            DataType::Int => (StackFrameValue::Int(0), 4),
            DataType::Long => (StackFrameValue::Long(0), 8),
            DataType::Short => (StackFrameValue::Short(0), 2),
            DataType::Boolean => (StackFrameValue::Boolean(false), 1),
            DataType::Unknown => {
                return Err(
                    JvmError::class_format(&class.class_name, "Invalid field type", None).into(),
                );
            }
        };
        *field.value.lock().unwrap() = value;
        if !FieldAccessFlag::Static.is_set(field.access_flag) {
            groups[width.trailing_zeros() as usize].push_back(field);
        }
    }
    // 从父类末尾接着放。优先选当前位置能对齐的最宽字段，空隙先让小字段填。
    let mut field_offset = OBJECT_HEADER_SIZE + class.instance_size;
    while let Some(smallest) = groups.iter().position(|g| !g.is_empty()) {
        field_offset = field_offset.next_multiple_of(1 << smallest);
        let mut group = (field_offset.trailing_zeros() as usize).min(3);
        while groups[group].is_empty() {
            group -= 1;
        }
        let field = groups[group].pop_front().unwrap();
        field.offset = field_offset - OBJECT_HEADER_SIZE;
        let width = 1 << group;
        if width == 8 {
            class.wide_offsets.push(field.offset);
        }
        field_offset += width;
    }
    class.instance_size = field_offset - OBJECT_HEADER_SIZE;
    for method in &class.method_info {
        let key = format!("{}.{}.{}", class.id, method.method_name, method.descriptor);
        let index = MethodIndex {
            class_id: method.class_id,
            method_id: method.method_id,
        };
        method_info_map.insert(key, index);
    }
    Ok(())
}

fn read_u16(cursor: &mut Cursor<Vec<u8>>, name: &str) -> Result<u16, JvmError> {
    cursor.read_u16::<BigEndian>().map_err(|_| {
        JvmError::class_format(name, "Truncated class file", Some(cursor.position() as u32))
    })
}

pub(super) fn utf8<'a>(
    pool: &'a [ConstantPoolInfo],
    index: u16,
    name: &str,
) -> Result<&'a str, JvmError> {
    match pool.get(index as usize) {
        Some(ConstantPoolInfo::Utf8(text)) if index != 0 => Ok(text),
        _ => Err(JvmError::class_format(
            name,
            "Invalid UTF-8 constant index",
            None,
        )),
    }
}

pub fn get_field(
    pool: &[ConstantPoolInfo],
    count: u16,
    cursor: &mut Cursor<Vec<u8>>,
    class_name: &str,
) -> Result<LinkedHashMap<String, FieldInfo>, Throwable> {
    let mut fields = LinkedHashMap::new();
    for _ in 0..count {
        let access_flag = read_u16(cursor, class_name)?;
        if FieldAccessFlag::Final.is_set(access_flag)
            && FieldAccessFlag::Volatile.is_set(access_flag)
        {
            return Err(JvmError::class_format(
                class_name,
                "Field cannot be both final and volatile",
                Some(cursor.position() as u32 - 2),
            )
            .into());
        }
        let name_index = read_u16(cursor, class_name)?;
        let descriptor_index = read_u16(cursor, class_name)?;
        let attribute_count = read_u16(cursor, class_name)?;
        let name = utf8(pool, name_index, class_name)?;
        let descriptor = utf8(pool, descriptor_index, class_name)?;
        let field = FieldInfo {
            access_flag,
            name_index,
            descriptor_index,
            attribute_count,
            attributes: get_attribute(pool, attribute_count, cursor)?,
            value: std::sync::Arc::new(crate::classfile::static_value::StaticValue::new(
                StackFrameValue::Null,
            )),
            field_name: name.to_owned(),
            data_type: parse_field_descriptor(descriptor)?,
            descriptor: descriptor.to_owned(),
            field_index: 0,
            offset: 0,
            class_name: class_name.to_owned(),
        };
        fields.insert(name.to_owned(), field);
    }
    Ok(fields)
}

fn get_method(
    pool: &[ConstantPoolInfo],
    count: u16,
    cursor: &mut Cursor<Vec<u8>>,
    class_name: &str,
) -> Result<Vec<MethodInfo>, Throwable> {
    let remaining = cursor
        .get_ref()
        .len()
        .saturating_sub(cursor.position() as usize);
    let mut methods = Vec::with_capacity(usize::from(count).min(remaining / 8));
    for _ in 0..count {
        let access_flag = read_u16(cursor, class_name)?;
        let name_index = read_u16(cursor, class_name)?;
        let descriptor_index = read_u16(cursor, class_name)?;
        let attributes_count = read_u16(cursor, class_name)?;
        let attributes = get_attribute(pool, attributes_count, cursor)?;
        let code_count = attributes
            .iter()
            .filter(|a| matches!(a, AttributeInfo::Code(_)))
            .count();
        let needs_code = !MethodAccessFlag::Native.is_set(access_flag)
            && !MethodAccessFlag::Abstract.is_set(access_flag);
        if code_count != usize::from(needs_code) {
            return Err(JvmError::class_format(
                class_name,
                "Invalid number of Code attributes",
                None,
            )
            .into());
        }
        methods.push(MethodInfo {
            access_flag,
            name_index,
            descriptor_index,
            attributes_count,
            attributes,
            param: Vec::new(),
            body: Default::default(),
            method_id: 0,
            class_id: 0,
        });
    }
    Ok(methods)
}

// 在 Code 属性自己的边界内读取，不能借用后一个属性的字节。
fn read_code(mut data: &[u8], pool: &[ConstantPoolInfo]) -> Result<CodeAttribute, Throwable> {
    let invalid = || JvmError::class_format("class", "Invalid Code attribute", None);
    let max_stack = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
    let max_locals = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
    let length = data.read_u32::<BigEndian>().map_err(|_| invalid())?;
    if !(1..=65535).contains(&length) {
        return Err(invalid().into());
    }
    let bytes = data.get(..length as usize).ok_or_else(invalid)?;
    data = &data[bytes.len()..];
    let count = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
    let mut handlers = Vec::new();
    for _ in 0..count {
        let start = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
        let end = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
        let handler = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
        let catch = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
        if start >= end
            || u32::from(end) > length
            || u32::from(handler) >= length
            || (catch != 0 && !matches!(pool.get(catch as usize), Some(ConstantPoolInfo::Class(_))))
        {
            return Err(invalid().into());
        }
        handlers.push(ExceptionTable::new(start, end, handler, catch));
    }
    let mut code = CodeAttribute::new(
        max_stack,
        max_locals,
        length,
        bytes.to_vec(),
        count,
        handlers,
    );
    code_attributes(data, pool, &mut code)?;
    Ok(code)
}

fn code_attributes(
    mut data: &[u8],
    pool: &[ConstantPoolInfo],
    code: &mut CodeAttribute,
) -> Result<(), Throwable> {
    let invalid = || JvmError::class_format("class", "Invalid Code attribute", None);
    let count = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
    let lines = &mut code.line_numbers;
    for _ in 0..count {
        let index = data.read_u16::<BigEndian>().map_err(|_| invalid())? as usize;
        let len = data.read_u32::<BigEndian>().map_err(|_| invalid())? as usize;
        let mut body = data.get(..len).ok_or_else(invalid)?;
        data = &data[len..];
        let attr = utf8(pool, index as u16, "class")?;
        if attr == "StackMapTable" {
            if code.stack_map.is_some() {
                return Err(invalid().into());
            }
            code.stack_map = Some(body.to_vec());
        } else if attr == "LineNumberTable" {
            let n = body.read_u16::<BigEndian>().map_err(|_| invalid())?;
            for _ in 0..n {
                let pc = body.read_u16::<BigEndian>().map_err(|_| invalid())?;
                let line = body.read_u16::<BigEndian>().map_err(|_| invalid())?;
                lines.push((pc, line));
            }
            if !body.is_empty() {
                return Err(invalid().into());
            }
        }
    }
    if !data.is_empty() {
        return Err(invalid().into());
    }
    lines.sort_unstable_by_key(|&(pc, _)| pc);
    Ok(())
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
    constant_pool: &[ConstantPoolInfo],
    cnt: u16,
    cursor: &mut Cursor<Vec<u8>>,
) -> Result<Vec<AttributeInfo>, Throwable> {
    let remaining = cursor
        .get_ref()
        .len()
        .saturating_sub(cursor.position() as usize);
    let mut ans: Vec<AttributeInfo> = Vec::with_capacity(usize::from(cnt).min(remaining / 6));
    for _i in 0..cnt {
        let invalid = || JvmError::class_format("class", "Invalid attribute", None);
        let attribute_name_index = cursor.read_u16::<BigEndian>().map_err(|_| invalid())?;
        let attribute_length = cursor.read_u32::<BigEndian>().map_err(|_| invalid())?;
        if cursor.position() + u64::from(attribute_length) > cursor.get_ref().len() as u64 {
            return Err(invalid().into());
        }
        let mut attr_info = vec![0; attribute_length as usize];
        cursor.read_exact(&mut attr_info).map_err(|_| invalid())?;
        let attr_name = utf8(constant_pool, attribute_name_index, "class")?;
        if matches!(
            attr_name,
            "InnerClasses"
                | "EnclosingMethod"
                | "Signature"
                | "RuntimeVisibleAnnotations"
                | "RuntimeVisibleTypeAnnotations"
                | "RuntimeVisibleParameterAnnotations"
                | "AnnotationDefault"
                | "MethodParameters"
        ) {
            ans.push(AttributeInfo::Reflection(attr_name.to_owned(), attr_info));
        } else if attr_name == "ConstantValue" {
            if attr_info.len() != 2
                || ans
                    .iter()
                    .any(|a| matches!(a, AttributeInfo::ConstantValue(_)))
            {
                return Err(invalid().into());
            }
            ans.push(AttributeInfo::ConstantValue(u16::from_be_bytes([
                attr_info[0],
                attr_info[1],
            ])));
        } else if attr_name == "BootstrapMethods" {
            if ans
                .iter()
                .any(|a| matches!(a, AttributeInfo::BootstrapMethods(_)))
            {
                return Err(invalid().into());
            }
            ans.push(bootstrap_methods(&attr_info)?);
        } else if attr_name == "SourceFile" {
            if attr_info.len() != 2 {
                return Err(
                    JvmError::class_format("class", "Invalid SourceFile length", None).into(),
                );
            }
            let idx = u8s_to_u16(&attr_info) as usize;
            let Some(ConstantPoolInfo::Utf8(name)) = constant_pool.get(idx) else {
                return Err(
                    JvmError::class_format("class", "Invalid SourceFile index", None).into(),
                );
            };
            ans.push(AttributeInfo::SourceFile(name.clone()));
        } else if attr_name == "Exceptions" {
            // throws 声明使用 CONSTANT_Class 索引，与 Code 内的异常处理表相互独立。
            if attr_info.len() < 2
                || attr_info.len() != 2 + 2 * u8s_to_u16(&attr_info[..2]) as usize
            {
                return Err(
                    JvmError::class_format("class", "Invalid Exceptions length", None).into(),
                );
            }
            let indices = attr_info[2..].chunks_exact(2).map(u8s_to_u16).collect();
            ans.push(AttributeInfo::Exceptions(indices));
        } else if attr_name == "Code" {
            ans.push(AttributeInfo::Code(read_code(&attr_info, constant_pool)?));
        }
    }
    ans.shrink_to_fit();
    Ok(ans)
}

fn read_constant(reader: &mut impl Read, major_version: u16) -> io::Result<ConstantPoolInfo> {
    use ConstantPoolInfo as Cp;
    let tag = reader.read_u8()?;
    Ok(match tag {
        1 => {
            let length = reader.read_u16::<BigEndian>()?;
            let mut bytes = vec![0; length as usize];
            reader.read_exact(&mut bytes)?;
            let text = u8c::decode_java_mutf8(&bytes, major_version).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "Invalid modified UTF-8")
            })?;
            Cp::Utf8(text)
        }
        3 => Cp::Integer(reader.read_i32::<BigEndian>()?),
        4 => Cp::Float(reader.read_f32::<BigEndian>()?),
        5 => Cp::Long(reader.read_i64::<BigEndian>()?),
        6 => Cp::Double(reader.read_f64::<BigEndian>()?),
        7 => Cp::Class(reader.read_u16::<BigEndian>()?),
        8 => Cp::String(reader.read_u16::<BigEndian>()?),
        9 => Cp::Fieldref(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        10 => Cp::Methodref(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        11 => Cp::InterfaceMethodref(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        12 => Cp::NameAndType(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        15 => Cp::MethodHandle(reader.read_u8()?, reader.read_u16::<BigEndian>()?),
        16 => Cp::MethodType(reader.read_u16::<BigEndian>()?),
        18 => Cp::InvokeDynamic(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        19 => Cp::Module(reader.read_u16::<BigEndian>()?),
        20 => Cp::Package(reader.read_u16::<BigEndian>()?),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unknown constant pool tag",
            ))
        }
    })
}

fn read_constant_pool_info(
    count: u16,
    major_version: u16,
    reader: &mut Cursor<Vec<u8>>,
    name: &str,
) -> Result<Vec<ConstantPoolInfo>, Throwable> {
    use ConstantPoolInfo as Cp;
    if count == 0 {
        return Err(JvmError::class_format(name, "Empty constant pool", Some(8)).into());
    }
    // 索引 0 和 long/double 后面的槽不可引用。
    let remaining = reader
        .get_ref()
        .len()
        .saturating_sub(reader.position() as usize);
    let mut pool = Vec::with_capacity(usize::from(count).min(remaining / 3 + 1));
    pool.push(Cp::Unusable);
    while pool.len() < usize::from(count) {
        let entry = read_constant(reader, major_version).map_err(|e| {
            JvmError::class_format(
                name,
                format!("Invalid constant pool entry: {e}"),
                Some(reader.position() as u32),
            )
        })?;
        let wide = matches!(entry, Cp::Long(_) | Cp::Double(_));
        pool.push(entry);
        if wide {
            if pool.len() == usize::from(count) {
                return Err(
                    JvmError::class_format(name, "Missing wide constant slot", None).into(),
                );
            }
            pool.push(Cp::Unusable);
        }
    }
    // 允许向后引用，因此要等常量池读完再检查索引和目标类型。
    let at = |index: u16| pool.get(usize::from(index));
    for entry in &pool {
        let valid = match *entry {
            Cp::Class(i) | Cp::String(i) | Cp::MethodType(i) | Cp::Module(i) | Cp::Package(i) => {
                matches!(at(i), Some(Cp::Utf8(_)))
            }
            Cp::NameAndType(n, d) => {
                matches!(at(n), Some(Cp::Utf8(_))) && matches!(at(d), Some(Cp::Utf8(_)))
            }
            Cp::Fieldref(owner, sig)
            | Cp::Methodref(owner, sig)
            | Cp::InterfaceMethodref(owner, sig) => {
                matches!(at(owner), Some(Cp::Class(_)))
                    && matches!(at(sig), Some(Cp::NameAndType(..)))
            }
            Cp::InvokeDynamic(_, sig) => matches!(at(sig), Some(Cp::NameAndType(..))),
            Cp::MethodHandle(kind, i) => match kind {
                1..=4 => matches!(at(i), Some(Cp::Fieldref(..))),
                5 | 8 => matches!(at(i), Some(Cp::Methodref(..))),
                6 | 7 => matches!(at(i), Some(Cp::Methodref(..) | Cp::InterfaceMethodref(..))),
                9 => matches!(at(i), Some(Cp::InterfaceMethodref(..))),
                _ => false,
            },
            _ => true,
        };
        if !valid {
            return Err(
                JvmError::class_format(name, "Invalid constant pool reference", None).into(),
            );
        }
    }
    Ok(pool)
}

// 只加载并缓存类信息。查字段、查方法、读反射信息都不执行 Java 代码。
pub fn find_class<'a>(
    class_name: &String,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &'a mut Metaspace,
) -> Result<&'a Class, Throwable> {
    if let Some(&id) = metaspace.class_map.read().unwrap().get(class_name) {
        return Ok(&metaspace.classes[id]);
    }

    let class = load_class(class_name, vm_stack, heap, metaspace)?;
    let id = register_class(class, heap, metaspace)?;
    Ok(&metaspace.classes[id])
}

// 普通 class 文件和 invokedynamic 生成的类共用字段布局、方法表和 GC 注册。
pub(crate) fn register_class(
    class: Class,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<usize, Throwable> {
    publish_class(class, heap, metaspace, false)
}

fn publish_class(
    mut class: Class,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
    explicit: bool,
) -> Result<usize, Throwable> {
    // 验证整个类后再发布，失败时不能留下可被其他线程或 JIT 看到的方法。
    super::verifier::verify(&mut class, metaspace)?;
    let registry = &metaspace.shared;
    let mut builtins = registry.class_map.write().unwrap();
    let mut loaders = registry.loaders.write().unwrap();
    let id = metaspace.classes.len();
    let namespace = class.loader.namespace();
    let names = if let Loader::User(object) = class.loader {
        loaders.initiated.entry(object).or_default()
    } else {
        &mut *builtins
    };
    if let Some(&id) = names.get(&class.class_name) {
        if explicit {
            return Err(JvmError::LinkageError(format!(
                "Duplicate definition of {}",
                class.class_name
            ))
            .into());
        }
        return Ok(id);
    }
    loaders.check(&builtins, namespace, &class.class_name, id)?;
    class.id = id;
    let mut methods = registry.method_area.write().unwrap();
    parse_method_field(&mut class, &mut methods)?;
    heap.register_class(&class);
    metaspace
        .unloaded_parents
        .get_mut()
        .remove(&class.class_name);
    if let Loader::User(object) = class.loader {
        heap.class_pool
            .lock()
            .unwrap()
            .entry(class.loader)
            .or_default();
        loaders
            .initiated
            .get_mut(&object)
            .unwrap()
            .insert(class.class_name.clone(), id);
    } else {
        builtins.insert(class.class_name.clone(), id);
    }
    metaspace.classes.push(class);
    if explicit {
        registry
            .definitions
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }
    Ok(id)
}

// new、访问静态字段、调用静态方法时才主动初始化声明类。
pub fn init_class<'a>(
    class_name: &String,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &'a mut Metaspace,
) -> Result<&'a Class, Throwable> {
    let id = find_class(class_name, vm_stack, heap, metaspace)?.id;
    init_class_id(id, vm_stack, heap, metaspace)?;
    Ok(&metaspace.classes[id])
}

pub(crate) fn init_class_id(
    id: usize,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let class = &metaspace.classes[id];
    let class_name = &class.class_name;
    if class.init.initialized() {
        return Ok(());
    }
    let init = class.init.clone();
    let owner = std::thread::current().id();
    loop {
        let mut state = init.state.lock().unwrap();
        match *state {
            InitState::Initialized => return Ok(()),
            InitState::Initializing(thread) if thread == owner => return Ok(()),
            InitState::Failed => {
                return Err(JvmError::no_class_def_found(
                    class_name,
                    "Could not initialize class",
                    None,
                )
                .into())
            }
            InitState::Loaded => {
                *state = InitState::Initializing(owner);
                break;
            }
            InitState::Initializing(_) => {
                // 进入安全点前释放类锁，等待期间 GC 可以扫描当前线程的栈。
                drop(state);
                heap.roots.pause(vm_stack, || {
                    let state = init.state.lock().unwrap();
                    drop(
                        init.changed
                            .wait_while(state, |s| matches!(s, InitState::Initializing(_)))
                            .unwrap(),
                    );
                });
            }
        }
    }

    // 先标记再初始化父类，父类的静态代码也可能访问当前类。
    let result = run_clinit(id, vm_stack, heap, metaspace);
    if let Err(error) = result {
        metaspace.classes[id].init.finish(InitState::Failed);
        return Err(error);
    }
    metaspace.classes[id].init.finish(InitState::Initialized);
    Ok(())
}

fn run_clinit(
    id: usize,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    loader::link_overrides(id, vm_stack, heap, metaspace)?;
    init_constants(id, vm_stack, heap, metaspace)?;
    let class = &metaspace.classes[id];
    if !class.is_interface() && !class.super_class_name.is_empty() {
        init_class_id(class.super_class_id, vm_stack, heap, metaspace)?;
        init_default_interfaces(id, vm_stack, heap, metaspace)?;
    }

    let thread_object = vm_stack
        .last()
        .map_or_else(|| metaspace.threads.main_id(), |frame| frame.thread_object);
    // <clinit> 使用单独的栈。GC 也要能遍历暂停的调用者。
    heap.roots.callers.push(std::mem::take(vm_stack));
    let result = invoke::invoke(id, "<clinit>".into(), thread_object, heap, metaspace);
    *vm_stack = heap.roots.callers.pop().unwrap();
    match result {
        Err(Throwable::JavaObject(id)) => {
            crate::exception::initialization_error(id, vm_stack, heap, metaspace)
        }
        result => result,
    }
}

// javac 把编译期常量放在字段的 ConstantValue 属性里，<clinit> 不会再给它赋值。
// 父类初始化也可能读子类的常量，因此先写入这些静态字段。
fn init_constants(
    id: usize,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    use ConstantPoolInfo as Cp;
    use StackFrameValue as Value;
    let fields = space.classes[id]
        .field_info
        .iter()
        .filter(|(_, field)| FieldAccessFlag::Static.is_set(field.access_flag))
        .filter_map(|(name, field)| {
            field.attributes.iter().find_map(|attr| match attr {
                AttributeInfo::ConstantValue(index) => Some((name.clone(), *index as usize)),
                _ => None,
            })
        })
        .collect::<Vec<_>>();
    for (name, index) in fields {
        let class = &space.classes[id];
        let invalid = || JvmError::class_format(&class.class_name, "Invalid ConstantValue", None);
        let desc = class.field_info[&name].descriptor.as_str();
        let value = match (desc, class.constant_pool.get(index)) {
            ("J", Some(Cp::Long(n))) => Value::Long(*n),
            ("F", Some(Cp::Float(n))) => Value::Float(*n),
            ("D", Some(Cp::Double(n))) => Value::Double(*n),
            ("I" | "C" | "Z" | "B" | "S", Some(Cp::Integer(n))) => Value::Int(*n)
                .narrow_int(desc.as_bytes()[0])
                .ok_or_else(invalid)?,
            ("Ljava/lang/String;", Some(Cp::String(i))) => {
                let text = utf8(&class.constant_pool, *i, &class.class_name)?.to_owned();
                Value::Reference(crate::utils::java::string_literal(
                    text, stack, heap, space,
                )?)
            }
            _ => return Err(invalid().into()),
        };
        heap.store_static(
            &mut space.classes[id].field_info[&name].value.lock().unwrap(),
            value,
        );
    }
    Ok(())
}

// Java 8 初始化一个类时，按父接口优先的顺序初始化声明了 default 方法的接口。
// 直接使用一个接口的静态成员时，不会连带初始化它的父接口。
fn init_default_interfaces(
    id: usize,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    for parent in loader::interfaces(id, vm_stack, heap, metaspace)? {
        let interface = &metaspace.classes[parent];
        let has_default = interface.method_info.iter().any(|method| {
            !MethodAccessFlag::Static.is_set(method.access_flag)
                && !MethodAccessFlag::Abstract.is_set(method.access_flag)
                && !MethodAccessFlag::Private.is_set(method.access_flag)
        });
        init_default_interfaces(interface.id, vm_stack, heap, metaspace)?;
        if has_default {
            init_class_id(parent, vm_stack, heap, metaspace)?;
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

#[cfg(test)]
mod class_file_tests {
    use super::*;

    #[test]
    fn defining_an_interface_invalidates_other_threads_type_checks() {
        use crate::interpreter::instructions::opcode_instanceof::assignable;
        use ConstantPoolInfo as Cp;
        let mut heap = Heap::with_limit(4096);
        let mut loader = Metaspace::create();
        let mut child = Class::new();
        child.class_name = "Child".into();
        child.constant_pool = vec![Cp::Unusable, Cp::Class(2), Cp::Utf8("Parent".into())];
        child.interfaces.push(1);
        register_class(child, &mut heap, &mut loader).unwrap();

        let mut reader = Metaspace {
            shared: loader.shared.clone(),
            classes: loader.classes.share(),
            ..Metaspace::create()
        };
        reader.unloaded_parents.get_mut().insert(
            "Parent".into(),
            std::sync::Arc::from(["OldInterface".to_string()]),
        );
        assert!(assignable("Child", "OldInterface", &reader).unwrap());
        let mut parent = Class::new();
        parent.class_name = "Parent".into();
        publish_class(parent, &mut heap, &mut loader, true).unwrap();
        assert!(!assignable("Child", "OldInterface", &reader).unwrap());
    }

    #[test]
    fn superclass_must_match_the_class_kind() {
        // 常量池只含 A 和 B，分别由 #2 和 #4 引用。
        let header = b"\xca\xfe\xba\xbe\0\0\0\x34\0\x05\x01\0\x01A\x07\0\x01\x01\0\x01B\x07\0\x03";
        let parse = |flags: u16, parent: u16| {
            let mut bytes = header.to_vec();
            for n in [flags, 2, parent, 0, 0, 0, 0] {
                bytes.extend(n.to_be_bytes());
            }
            parse_class(&"A".to_string(), bytes)
        };
        parse(0x21, 4).unwrap();
        for invalid in [parse(0x21, 0), parse(0x601, 4)] {
            assert_eq!(invalid.unwrap_err().type_name(), "ClassFormatError");
        }
    }

    #[test]
    fn every_truncated_prefix_of_a_class_is_a_format_error() {
        // Java 8 空类 A，常量池含 A、java/lang/Object 和对应的两个 Class 项。
        let bytes = b"\xca\xfe\xba\xbe\0\0\0\x34\0\x05\x01\0\x01A\x07\0\x01\x01\0\x10java/lang/Object\x07\0\x03\
            \0\x21\0\x02\0\x04\0\0\0\0\0\0\0\0";
        let name = "A".to_owned();
        parse_class(&name, bytes.to_vec()).unwrap();
        for end in 0..bytes.len() {
            let err = parse_class(&name, bytes[..end].to_vec()).unwrap_err();
            assert!(
                matches!(err, Throwable::Error(JvmError::ClassFormatError { class_name, offset: Some(_), .. }) if class_name == name),
                "end={end}"
            );
        }
    }

    #[test]
    fn constant_pool_rejects_invalid_links_and_reserved_slots() {
        for (count, data) in [
            (0, &[][..]),
            (2, &[7, 0, 0]),                            // Class 指向索引 0
            (2, &[8, 0, 9]),                            // String 索引越界
            (2, &[7, 0, 1]),                            // Class 必须指向 Utf8
            (2, &[5, 0, 0, 0, 0, 0, 0, 0, 0]),          // long 缺第二槽
            (4, &[6, 0, 0, 0, 0, 0, 0, 0, 0, 7, 0, 2]), // 引用 double 的第二槽
        ] {
            let err = read_constant_pool_info(count, 52, &mut Cursor::new(data.to_vec()), "Test")
                .unwrap_err();
            assert_eq!(err.type_name(), "ClassFormatError");
        }
    }

    #[test]
    fn code_checks_bounds_and_exception_table_entries() {
        let header = [0, 0, 0, 1, 0, 0, 0, 1, 0xb1, 0, 1];
        let valid = [0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        let data = [&header[..], &valid].concat();
        read_code(&data, &[]).unwrap();
        for end in 0..data.len() {
            assert!(read_code(&data[..end], &[]).is_err());
        }
        for index in [1, 3, 5, 7] {
            let mut invalid = valid;
            invalid[index] += 1;
            let data = [&header[..], &invalid].concat();
            assert!(read_code(&data, &[]).is_err());
        }
    }
}
