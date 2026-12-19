use std::{collections::HashMap, sync::Arc};

use crate::{
    classfile::class::{Class, FieldInfo, MethodIndex, MethodInfo},
    common::{
        error::Throwable,
        param::DataType,
        value::StackFrameValue,
    },
};

#[derive(Debug)]
pub struct Metaspace {
    pub threads: Arc<super::threads::Threads>,
    pub(crate) start_time: std::time::SystemTime,
    pub(crate) uptime: std::time::Instant,
    pub vm_options: Vec<String>,
    pub classes: Vec<Class>,
    pub class_map: HashMap<String, usize>,
    // 每条 invokedynamic 指令首次链接后，缓存目标类或链接错误。
    pub(crate) dynamic_sites: HashMap<(usize, u16, usize), Result<usize, Throwable>>,
    // MethodInfo 只存放在声明类的 method_info 中。
    pub method_area: HashMap<String, MethodIndex>,
}

impl Metaspace {
    //创建元空间
    pub fn create() -> Metaspace {
        Metaspace {
            threads: Arc::default(),
            start_time: std::time::SystemTime::now(),
            uptime: std::time::Instant::now(),
            vm_options: Vec::new(),
            classes: vec![],
            class_map: HashMap::new(),
            method_area: HashMap::new(),
            dynamic_sites: HashMap::new(),
        }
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
        let id = self.class_map.get(class_name).ok_or_else(|| {
            crate::common::error::JvmError::no_class_def_found(class_name, "Field owner not loaded", None)
        })?;
        let owner = &self.classes[*id];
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

    pub(crate) fn declared_method(
        &self,
        class_name: &str,
        method_name: &str,
        descriptor: &str,
    ) -> Option<MethodIndex> {
        let key = format!("{class_name}.{method_name}.{descriptor}");
        self.method_area.get(&key).copied()
    }

    pub(crate) fn lookup_method(
        &self,
        mut class_id: usize,
        method_name: &str,
        descriptor: &str,
    ) -> Option<MethodIndex> {
        loop {
            let class = &self.classes[class_id];
            if let Some(index) = self.declared_method(&class.class_name, method_name, descriptor) {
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
        class_name: &String,
        method_name: &String,
        descriptor: &String,
    ) -> Option<&MethodInfo> {
        self.declared_method(class_name, method_name, descriptor)
            .map(|index| self.method_at(index))
    }

    pub fn get_method_from_root(
        &self,
        class_name: &String,
        method_name: &String,
        descriptor: &String,
    ) -> (Option<&MethodInfo>, &Class) {
        let id = self.class_map[class_name];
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
        class_name: &String,
        field_name: &String,
    ) -> Result<StackFrameValue, Throwable> {
        let class_id = self.class_map.get(class_name).unwrap();
        let mut class = &self.classes[*class_id];
        if class.field_info.contains_key(field_name) {
            return Ok(class.field_info.get(field_name).unwrap().value);
        }
        while !class.field_info.contains_key(field_name) {
            class = &self.classes[class.super_class_id];
            if class.field_info.contains_key(field_name) {
                return Ok(class.field_info.get(field_name).unwrap().value);
            }
            if class.super_class_name.is_empty() {
                break;
            }
        }
        return Err(Throwable::Error(
            crate::common::error::JvmError::NoSuchFieldError {
                class_name: class_name.clone(),
                field_name: field_name.clone(),
                field_descriptor: None,
                message:"NoSuchFieldError".to_string(),
            },
        ));
    }

    pub fn put_field_value_to_root(
        &mut self,
        class_name: &String,
        field_name: &String,
        value: StackFrameValue,
    ) -> Result<(), Throwable> {
        let mut id = self.class_map[class_name];
        loop {
            let class = &mut self.classes[id];
            if let Some(field) = class.field_info.get_mut(field_name) {
                field.value = value;
                return Ok(());
            }
            if class.super_class_name.is_empty() {
                break;
            }
            id = class.super_class_id;
        }
        return Err(Throwable::Error(
            crate::common::error::JvmError::NoSuchFieldError {
                class_name: class_name.clone(),
                field_name: field_name.clone(),
                field_descriptor: None,
                message:"NoSuchFieldError".to_string(),
            },
        ));
    }


    /**
     * 判断一个类是否是另一个类的子类，需要考虑多级集成的问题
     */
    pub fn is_subclass(&self,class_name:&str,sub_class_name:&str) ->bool{
        let class_id = self.class_map.get(class_name);
        if class_id.is_some(){
            let mut class_id = class_id.unwrap();
            while self.classes[*class_id].super_class_name != "" {
                if self.classes[*class_id].super_class_name == sub_class_name{
                    return true;
                }
                class_id = &self.classes[*class_id].super_class_id;
            }
        }
        return false;
    }
    
}
