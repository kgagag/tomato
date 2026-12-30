use linked_hash_map::LinkedHashMap;
use std::{collections::HashMap, sync::Arc};

use crate::common::param::DataType;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InitState {
    Loaded,
    Initializing(std::thread::ThreadId),
    Initialized,
    Failed,
}

// 类和方法注册后不再移动下标，Vec 扩容也不会使这两个下标失效。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MethodIndex {
    pub class_id: u32,
    pub method_id: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum InvocationKind {
    Virtual,
    Interface,
    Special,
    Static,
}

#[derive(Debug, Clone)]
pub(crate) struct ParameterLayout {
    // 同一个常量池项可能同时用于 super 调用和虚调用。
    pub last_call: Option<(InvocationKind, u32, MethodIndex)>,
    pub previous_call: Option<(InvocationKind, u32, MethodIndex)>,
    pub static_target: Option<MethodIndex>,
    pub declared: Option<MethodIndex>,
    // 接口声明只需解析一次，具体实现仍取决于接收者。
    pub interface_resolved: bool,
    pub has_reference_args: bool,
    pub slots: usize,
    // 每个参数在原始描述符中的字节范围，避免复制类名。
    pub parameters: Vec<std::ops::Range<usize>>,
}

// 保留按常量池下标直接访问。仅扩展到本线程实际用过的最大下标。
#[derive(Debug)]
pub(crate) struct ResolutionCache<T> {
    slots: Vec<Option<Box<T>>>,
}

impl<T> Default for ResolutionCache<T> {
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<T> ResolutionCache<T> {
    #[inline]
    pub fn get(&self, index: usize) -> Option<&T> {
        self.slots.get(index)?.as_deref()
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.slots.get_mut(index)?.as_deref_mut()
    }

    pub fn insert(&mut self, index: usize, value: T) {
        if index >= self.slots.len() {
            self.slots.resize_with(index + 1, || None);
        }
        self.slots[index] = Some(Box::new(value));
    }
}

#[derive(Debug, Default)]
pub(crate) struct Resolution {
    // 声明按常量池解析，分派还必须区分调用种类和实际类型。
    pub(crate) dispatch: HashMap<(usize, InvocationKind, u32), MethodIndex>,
    // 只缓存已由解释器成功链接并初始化的 Lambda 类。
    pub(crate) lambdas: HashMap<(u16, usize), usize>,
    // 同一常量池项可以被多条字节码复用，优化决策按方法和指令位置统计。
    pub(crate) profiles: HashMap<(u16, usize), crate::jit::profile::Receivers>,
    // 声明方法和参数布局使用同一个常量池下标。
    pub(crate) parameter_layouts: ResolutionCache<ParameterLayout>,
    // 按调用类的常量池下标缓存 new 的目标类，以及静态字段的声明类和字段名。
    // 用户加载器可能委派给任意父加载器，JIT 只使用已完成访问检查的解析结果。
    pub(crate) resolved_types: HashMap<String, usize>,
    pub(crate) new_classes: HashMap<u16, usize>,
    pub(crate) static_fields: ResolutionCache<StaticField>,
    pub(crate) checked_types: std::collections::HashSet<u16>,
    // Fieldref 下标 -> 引用的类和解析到的实例字段（可能声明在父类）。
    pub(crate) instance_fields: ResolutionCache<InstanceField>,
}

#[derive(Debug, Clone)]
pub struct Class {
    pub(crate) loader: crate::classloader::loader::Loader,
    pub(crate) protection_domain: Option<u32>,
    pub init: Arc<Initialization>,
    pub(crate) lambda_host: Option<usize>,
    pub(crate) serialization_accessor: bool,
    pub(crate) has_finalizer: bool,
    pub magic: u32,
    pub minor_version: u16,
    pub major_version: u16,
    pub constant_pool_count: u16,
    pub constant_pool: Vec<ConstantPoolInfo>,
    pub access_flags: u16,
    pub this_class: u16,
    pub super_class: u16,
    pub interface_count: u16,
    pub interfaces: Vec<u16>,
    pub fields_count: u16,
    /// Bytes occupied by inherited and declared instance fields.
    pub instance_size: u32,
    pub(crate) wide_offsets: Vec<u32>,
    pub field_info: LinkedHashMap<String, FieldInfo>,
    pub methods_count: u16,
    pub method_info: Vec<MethodInfo>,
    pub attributes_count: u16,
    pub attribute_info: Vec<AttributeInfo>,
    pub id: usize,
    pub class_name: String,
    pub super_class_name: String,
    pub super_class_id: usize,
}

#[derive(Debug)]
pub struct Initialization {
    pub state: std::sync::Mutex<InitState>,
    pub changed: std::sync::Condvar,
    done: std::sync::atomic::AtomicBool,
}

impl Default for Initialization {
    fn default() -> Self {
        Self {
            state: std::sync::Mutex::new(InitState::Loaded),
            changed: Default::default(),
            done: false.into(),
        }
    }
}

impl Initialization {
    pub fn initialized(&self) -> bool {
        self.done.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn finish(&self, state: InitState) {
        let mut guard = self.state.lock().unwrap();
        *guard = state;
        self.done.store(
            state == InitState::Initialized,
            std::sync::atomic::Ordering::Release,
        );
        self.changed.notify_all();
    }
}

impl Default for Class {
    fn default() -> Self {
        Self::new()
    }
}

impl Class {
    pub(crate) fn is_final(&self) -> bool {
        const ACC_FINAL: u16 = 0x0010;
        self.access_flags & ACC_FINAL != 0
    }

    pub fn is_interface(&self) -> bool {
        const ACC_INTERFACE: u16 = 0x0200;
        self.access_flags & ACC_INTERFACE != 0
    }

    // 子类可以声明同名字段，只有 Reference 原本的 referent 需要特殊处理。
    pub(crate) fn declared_referent(&self) -> Option<u32> {
        if self.class_name != "java/lang/ref/Reference" {
            return None;
        }
        self.field_info.get("referent").map(|f| f.offset)
    }

    pub fn interface_names(&self) -> Vec<String> {
        self.interfaces
            .iter()
            .filter_map(|&index| self.class_name_at(index).cloned())
            .collect()
    }

    pub fn class_name_at(&self, index: u16) -> Option<&String> {
        let ConstantPoolInfo::Class(name) = self.constant_pool.get(index as usize)? else {
            return None;
        };
        match self.constant_pool.get(*name as usize)? {
            ConstantPoolInfo::Utf8(name) => Some(name),
            _ => None,
        }
    }

    pub fn new() -> Self {
        Self {
            loader: Default::default(),
            protection_domain: None,
            init: Arc::default(),
            lambda_host: None,
            serialization_accessor: false,
            has_finalizer: false,
            magic: 0,
            minor_version: 0,
            major_version: 0,
            constant_pool_count: 0,
            constant_pool: Vec::new(),
            access_flags: 0,
            this_class: 0,
            super_class: 0,
            interface_count: 0,
            interfaces: Vec::new(),
            fields_count: 0,
            instance_size: 0,
            wide_offsets: Vec::new(),
            field_info: LinkedHashMap::new(),
            methods_count: 0,
            method_info: Vec::new(),
            attributes_count: 0,
            attribute_info: Vec::new(),
            id: 0,
            class_name: String::new(),
            super_class_name: String::new(),
            super_class_id: 0,
        }
    }
}

// 定义 AccessFlag 枚举，每个变量代表不同的访问标志
#[derive(Debug, Clone, Copy)]
#[repr(u16)]
pub enum FieldAccessFlag {
    Public = 0x0001,
    Private = 0x0002,
    Protected = 0x0004,
    Static = 0x0008,
    Final = 0x0010,
    Volatile = 0x0040,
    Transient = 0x0080,
    Synthetic = 0x1000,
    Enum = 0x4000,
}

impl FieldAccessFlag {
    pub fn is_set(self, flags: u16) -> bool {
        flags & (self as u16) != 0
    }
}

#[derive(Debug, Clone, Copy)]
#[repr(u16)]
pub enum MethodAccessFlag {
    Public = 0x0001,
    Private = 0x0002,
    Protected = 0x0004,
    Static = 0x0008,
    Final = 0x0010,
    Synchronized = 0x0020,
    Bridge = 0x0040,
    Varargs = 0x0080,
    Native = 0x0100,
    Abstract = 0x0400,
    Strict = 0x0800,
    Synthetic = 0x1000,
}

impl MethodAccessFlag {
    pub fn is_set(self, flags: u16) -> bool {
        flags & (self as u16) != 0
    }
}

#[derive(Debug, Clone)]
pub struct MethodInfo {
    pub access_flag: u16,
    pub name_index: u16,
    pub descriptor_index: u16,
    pub attributes_count: u16,
    pub param: Vec<DataType>,
    pub attributes: Vec<AttributeInfo>,
    pub class_id: u32,
    pub method_id: u16,
    // 与 Code 属性和执行中的栈帧共用名称、描述符和字节码。
    pub body: Arc<MethodBody>,
}

impl std::ops::Deref for MethodInfo {
    type Target = MethodBody;

    fn deref(&self) -> &MethodBody {
        &self.body
    }
}

impl MethodInfo {
    pub(crate) fn is_object_init(&self) -> bool {
        self.method_name == "<init>" && self.class_name == "java/lang/Object"
    }
}

// 只缓存已解析的静态槽，不复制字段当前值。所有线程、反射和 JIT 共享同一个槽。
#[derive(Debug)]
pub(crate) struct StaticField {
    pub declaring: usize,
    pub name: String,
    pub descriptor: String,
    pub access_flag: u16,
    pub value: Arc<super::static_value::StaticValue>,
}

// 实例字段只缓存定位和访问检查需要的信息。字段值始终从当前对象读取。
#[derive(Debug, Clone)]
pub(crate) struct InstanceField {
    pub owner_id: usize,
    pub declaring: usize,
    pub field_name: String,
    pub descriptor: String,
    pub access_flag: u16,
    pub data_type: DataType,
    pub offset: u32,
}

#[derive(Debug, Clone)]
pub struct FieldInfo {
    pub access_flag: u16,
    pub name_index: u16,
    pub descriptor_index: u16,
    pub attribute_count: u16,
    pub attributes: Vec<AttributeInfo>,
    pub field_name: String,
    pub value: Arc<super::static_value::StaticValue>,
    pub data_type: DataType,
    pub descriptor: String,
    pub field_index: u16,
    pub offset: u32,
    pub class_name: String,
}

#[derive(Debug, Clone)]
pub struct BootstrapMethod {
    pub handle: u16,
    pub arguments: Vec<u16>,
}

#[derive(Debug, Clone)]
pub enum AttributeInfo {
    Code(CodeAttribute),
    ConstantValue(u16),
    BootstrapMethods(Vec<BootstrapMethod>),
    Exceptions(Vec<u16>),
    SourceFile(String),
    Reflection(String, Vec<u8>),
}

// 每个 Java 方法只保存一份字节码，所有执行这个方法的栈帧共享它。
#[derive(Debug, Clone, Default)]
pub struct MethodBody {
    pub class_name: String,
    pub method_name: String,
    pub descriptor: String,
    pub code: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct CodeAttribute {
    pub max_stack: u16,
    pub max_locals: u16,
    pub code_length: u32,
    pub body: Arc<MethodBody>,
    pub exception_table_length: u16,
    pub exception_table: Vec<ExceptionTable>,
    pub(crate) stack_map: Option<Vec<u8>>,
    pub line_numbers: Vec<(u16, u16)>,
}

impl CodeAttribute {
    pub fn new(
        max_stack: u16,
        max_locals: u16,
        code_length: u32,
        code: Vec<u8>,
        exception_table_length: u16,
        exception_table: Vec<ExceptionTable>,
    ) -> CodeAttribute {
        CodeAttribute {
            max_stack,
            max_locals,
            code_length,
            body: Arc::new(MethodBody {
                code,
                ..Default::default()
            }),
            exception_table_length,
            exception_table,
            stack_map: None,
            line_numbers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExceptionTable {
    pub start_pc: u16,
    pub end_pc: u16,
    pub handler_pc: u16,
    pub catch_type: u16,
}

impl ExceptionTable {
    pub fn new(start_pc: u16, end_pc: u16, handler_pc: u16, catch_type: u16) -> ExceptionTable {
        ExceptionTable {
            start_pc,
            end_pc,
            handler_pc,
            catch_type,
        }
    }
}

#[derive(Debug)]
pub struct Exception {}

#[derive(Debug, Clone)]
pub enum ConstantPoolInfo {
    Unusable,
    Utf8(String),
    Integer(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    Class(u16),
    String(u16),
    Fieldref(u16, u16),
    Methodref(u16, u16),
    InterfaceMethodref(u16, u16),
    NameAndType(u16, u16),
    MethodHandle(u8, u16),
    MethodType(u16),
    InvokeDynamic(u16, u16),
    Module(u16),
    Package(u16),
}

#[cfg(test)]
mod resolution_tests {
    use super::*;

    #[test]
    fn cached_slots_only_grow_as_far_as_needed() {
        let mut cache = ResolutionCache::default();
        assert!(cache.get(1000).is_none());
        assert_eq!(cache.slots.capacity(), 0);
        cache.insert(2, 12);
        assert_eq!(cache.slots.len(), 3);
        cache.insert(100, 110);
        cache.insert(1, 11);
        *cache.get_mut(2).unwrap() = 13;
        assert_eq!(cache.get(2), Some(&13));
        assert_eq!(cache.get(99), None);
        assert_eq!(cache.get(100), Some(&110));
    }
}
