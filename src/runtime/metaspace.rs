use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::{atomic::AtomicUsize, Arc, Mutex, RwLock},
};

use crate::{
    classfile::class::{Class, FieldInfo, MethodIndex, MethodInfo},
    common::{error::Throwable, param::DataType, value::StackFrameValue},
};

#[derive(Debug)]
pub struct Metaspace {
    pub(crate) linking: Vec<(crate::classloader::loader::Loader, String)>,
    pub(crate) jit: Option<Box<crate::jit::Jit>>,
    pub(crate) shared: Arc<SharedMetadata>,
    pub threads: Arc<super::threads::Threads>,
    pub(crate) start_time: std::time::SystemTime,
    pub(crate) uptime: std::time::Instant,
    pub vm_options: Vec<String>,
    pub classes: super::classes::Classes,
    // 和 classes 使用相同的类编号，按目标类型名缓存判断结果。
    pub(crate) type_version: Cell<usize>,
    pub(crate) type_checks: RefCell<Vec<HashMap<String, bool>>>,
    // 未加载的类只记住直接父接口和父类名，不保留整个 class 文件。
    pub(crate) unloaded_parents: RefCell<HashMap<String, Arc<[String]>>>,
    // Native 可能在执行期间加载新类，不能跨调用借用 classes 中的 MethodInfo。
    pub(crate) native_methods: HashMap<MethodIndex, Arc<MethodInfo>>,
}

impl std::ops::Deref for Metaspace {
    type Target = SharedMetadata;
    fn deref(&self) -> &SharedMetadata {
        &self.shared
    }
}

type DynamicSites = HashMap<(usize, u16, usize), Result<usize, Throwable>>;

#[derive(Debug, Default)]
pub struct SharedMetadata {
    pub(crate) definitions: AtomicUsize,
    pub(crate) code: crate::jit::CodeCache,
    // 内置路径由启动加载器优先查找。用户加载器各自记录定义和委派成功的类。
    pub(crate) loaders: RwLock<crate::classloader::loader::LoaderTable>,
    pub class_map: RwLock<HashMap<String, usize>>,
    // 每条 invokedynamic 指令首次链接后，缓存目标类或链接错误。
    pub(crate) dynamic_sites: Arc<Mutex<DynamicSites>>,
    pub method_area: RwLock<HashMap<String, MethodIndex>>,
}

impl Metaspace {
    //创建元空间
    pub fn create() -> Metaspace {
        Metaspace {
            linking: Vec::new(),
            jit: None,
            threads: Arc::default(),
            start_time: std::time::SystemTime::now(),
            uptime: std::time::Instant::now(),
            vm_options: Vec::new(),
            classes: Default::default(),
            shared: Default::default(),
            type_version: Cell::default(),
            type_checks: RefCell::default(),
            unloaded_parents: RefCell::default(),
            native_methods: HashMap::new(),
        }
    }

    pub fn class_id(&self, name: &str) -> usize {
        self.class_map.read().unwrap()[name]
    }

    pub fn get_field_tuple(
        &self,
        class_name: &str,
        field_name: &str,
        descriptor: &str,
    ) -> Result<(u16, u32, DataType, u16, String), Throwable> {
        let (_, field) = self.resolve_field(class_name, field_name, descriptor)?;
        Ok((
            field.field_index,
            field.offset,
            field.data_type.clone(),
            field.access_flag,
            field.class_name.clone(),
        ))
    }

    /// 保留 Fieldref 指向的类和实际声明字段的信息，分别检查类和成员的访问权限。
    pub(crate) fn resolve_field(
        &self,
        class_name: &str,
        field_name: &str,
        descriptor: &str,
    ) -> Result<(&Class, &FieldInfo), Throwable> {
        let id = self
            .class_map
            .read()
            .unwrap()
            .get(class_name)
            .copied()
            .ok_or_else(|| {
                crate::common::error::JvmError::no_class_def_found(
                    class_name,
                    "Field owner not loaded",
                    None,
                )
            })?;
        let owner = &self.classes[id];
        let mut class = owner;
        loop {
            if let Some(field) = class
                .field_info
                .get(field_name)
                .filter(|f| f.descriptor == descriptor)
            {
                return Ok((owner, field));
            }
            if class.super_class_name.is_empty() {
                break;
            }
            class = &self.classes[class.super_class_id];
        }
        Err(Throwable::Error(
            crate::common::error::JvmError::NoSuchFieldError {
                class_name: class_name.to_owned(),
                field_name: field_name.to_owned(),
                field_descriptor: Some(descriptor.to_owned()),
                message: "NoSuchFieldError".to_string(),
            },
        ))
    }

    pub(crate) fn method_at(&self, index: MethodIndex) -> &MethodInfo {
        &self.classes[index.class_id as usize].method_info[index.method_id as usize]
    }

    pub(crate) fn native_method(&mut self, index: MethodIndex) -> Arc<MethodInfo> {
        let method = self.native_methods.entry(index).or_insert_with(|| {
            let class = &self.classes[index.class_id as usize];
            Arc::new(class.method_info[index.method_id as usize].clone())
        });
        Arc::clone(method)
    }

    pub(crate) fn declared_method(
        &self,
        class_id: usize,
        method_name: &str,
        descriptor: &str,
    ) -> Option<MethodIndex> {
        let key = format!("{class_id}.{method_name}.{descriptor}");
        self.method_area.read().unwrap().get(&key).copied()
    }

    pub(crate) fn lookup_method(
        &self,
        mut class_id: usize,
        method_name: &str,
        descriptor: &str,
    ) -> Option<MethodIndex> {
        loop {
            let class = &self.classes[class_id];
            if let Some(index) = self.declared_method(class_id, method_name, descriptor) {
                return Some(index);
            }
            if class.super_class_name.is_empty() {
                return None;
            }
            class_id = class.super_class_id;
        }
    }

    pub fn get_method_from_pool(
        &self,
        class_name: &str,
        method_name: &str,
        descriptor: &str,
    ) -> Option<&MethodInfo> {
        self.declared_method(
            *self.class_map.read().unwrap().get(class_name)?,
            method_name,
            descriptor,
        )
        .map(|index| self.method_at(index))
    }

    pub fn get_method_from_root(
        &self,
        class_name: &str,
        method_name: &str,
        descriptor: &str,
    ) -> (Option<&MethodInfo>, &Class) {
        let id = self.class_id(class_name);
        match self.lookup_method(id, method_name, descriptor) {
            Some(index) => (
                Some(self.method_at(index)),
                &self.classes[index.class_id as usize],
            ),
            None => (None, &self.classes[id]),
        }
    }

    /**
     * 获取字段
     */
    pub fn get_field_value_from_root(
        &mut self,
        class_name: &str,
        field_name: &String,
    ) -> Result<StackFrameValue, Throwable> {
        let class_id = self.class_id(class_name);
        let mut class = &self.classes[class_id];
        if class.field_info.contains_key(field_name) {
            return Ok(*class
                .field_info
                .get(field_name)
                .unwrap()
                .value
                .lock()
                .unwrap());
        }
        while !class.field_info.contains_key(field_name) {
            class = &self.classes[class.super_class_id];
            if class.field_info.contains_key(field_name) {
                return Ok(*class
                    .field_info
                    .get(field_name)
                    .unwrap()
                    .value
                    .lock()
                    .unwrap());
            }
            if class.super_class_name.is_empty() {
                break;
            }
        }
        Err(Throwable::Error(
            crate::common::error::JvmError::NoSuchFieldError {
                class_name: class_name.to_owned(),
                field_name: field_name.clone(),
                field_descriptor: None,
                message: "NoSuchFieldError".to_string(),
            },
        ))
    }

    pub fn put_field_value_to_root(
        &mut self,
        class_name: &str,
        field_name: &String,
        value: StackFrameValue,
    ) -> Result<(), Throwable> {
        let mut id = self.class_id(class_name);
        loop {
            let class = &self.classes[id];
            if let Some(field) = class.field_info.get(field_name) {
                let mut slot = field.value.lock().unwrap();
                if let Some(marker) = self.threads.marker.get() {
                    for v in [*slot, value] {
                        if let StackFrameValue::Reference(id) = v {
                            marker.protect(id);
                        }
                    }
                }
                *slot = value;
                return Ok(());
            }
            if class.super_class_name.is_empty() {
                break;
            }
            id = class.super_class_id;
        }
        Err(Throwable::Error(
            crate::common::error::JvmError::NoSuchFieldError {
                class_name: class_name.to_owned(),
                field_name: field_name.clone(),
                field_descriptor: None,
                message: "NoSuchFieldError".to_string(),
            },
        ))
    }

    pub(crate) fn extends(&self, mut id: usize, parent: usize) -> bool {
        while id != parent {
            let class = &self.classes[id];
            if class.super_class_name.is_empty() {
                return false;
            }
            id = class.super_class_id;
        }
        true
    }

    pub fn is_subclass(&self, class_name: &str, parent: &str) -> bool {
        self.class_map
            .read()
            .unwrap()
            .get(class_name)
            .is_some_and(|&id| self.is_subclass_of(id, parent))
    }

    pub(crate) fn is_subclass_of(&self, mut id: usize, parent: &str) -> bool {
        while !self.classes[id].super_class_name.is_empty() {
            if self.classes[id].super_class_name == parent {
                return true;
            }
            id = self.classes[id].super_class_id;
        }
        false
    }
}
