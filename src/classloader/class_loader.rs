mod members;
pub use members::*;
mod constant_pool;
use constant_pool::*;
mod initialize;
pub use initialize::*;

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
