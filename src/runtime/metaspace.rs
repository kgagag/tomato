use std::{collections::HashMap, sync::Arc};

use crate::{
    classfile::class::{Class, FieldAccessFlag, MethodInfo},
    common::{
        error::Throwable,
        param::DataType,
        value::StackFrameValue,
    },
};

#[derive(Debug)]
pub struct Metaspace {
    pub(crate) world: Arc<crate::memory::gc::World>,
    pub threads: Arc<super::threads::Threads>,
    pub classes: Vec<Class>,
    pub class_map: HashMap<String, usize>,
    // 每条 invokedynamic 指令首次链接后，缓存目标类或链接错误。
    pub(crate) dynamic_sites: HashMap<String, Result<usize, Throwable>>,
    pub method_area: HashMap<String, MethodInfo>,
}

impl Metaspace {
    //创建元空间
    pub fn create() -> Metaspace {
        let threads = Arc::default();
        let world = Arc::new(crate::memory::gc::World {
            threads: Arc::downgrade(&threads),
            ..Default::default()
        });
        Metaspace {
            threads,
            world,
            classes: vec![],
            class_map: HashMap::new(),
            method_area: HashMap::new(),
            dynamic_sites: HashMap::new(),
        }
    }

    /// 从 Fieldref 指定的类向上查找，字段名和描述符必须同时匹配。
    pub fn get_field_tuple(
        &self,
        class_name: &str,
        field_name: &str,
        descriptor: &str,
    ) -> Result<(u16, u32, DataType, u16, String), Throwable> {
        let id = self.class_map.get(class_name).ok_or_else(|| {
            crate::common::error::JvmError::no_class_def_found(class_name, "Field owner not loaded", None)
        })?;
        let mut class = &self.classes[*id];
        loop {
            if let Some(field) = class
                .field_info
                .get(field_name)
                .filter(|f| f.descriptor == descriptor)
            {
                return Ok((
                    field.field_index,
                    field.offset,
                    field.data_type.clone(),
                    field.access_flag,
                    field.class_name.clone(),
                ));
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

    pub fn get_method_from_pool(
        &mut self,
        class_name: &String,
        method_name: &String,
        descriptor: &String,
    ) -> Option<&MethodInfo> {
        let key = format!("{}{}{}{}{}", class_name, ".", method_name, ".", descriptor);
        return self.method_area.get(&key);
    }

    /*
     * 获取方法
     */
    pub fn get_method_from_root(
        &mut self,
        class_name: &String,
        method_name: &String,
        descriptor: &String,
    ) -> (Option<&MethodInfo>, &Class) {
        let key = format!("{}{}{}{}{}", class_name, ".", method_name, ".", descriptor);
        let mut m: Option<&MethodInfo> = self.method_area.get(&key);
        if m.is_some() {
            return (m, &self.classes[*self.class_map.get(class_name).unwrap()]);
        }
        let mut curr_class_name = class_name.clone();
        while m.is_none() {
            let class_id = self.class_map.get(&curr_class_name).unwrap();
            let class = &self.classes[*class_id];
            if class.super_class_name.is_empty() {
                break;
            }
            let sub_key = format!(
                "{}{}{}{}{}",
                class.super_class_name, ".", method_name, ".", descriptor
            );
            m = self.method_area.get(&sub_key);
            if m.is_some() {
                let supper_class =
                    &self.classes[*self.class_map.get(&class.super_class_name).unwrap()];
                return (m, supper_class);
            }
            if class.super_class_name.is_empty() {
                break;
            }
            curr_class_name = class.super_class_name.clone();
        }
        (None, &self.classes[self.class_map[class_name]])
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
                if FieldAccessFlag::Static.is_set(field.access_flag) && matches!(field.data_type,
                    DataType::Reference(_) | DataType::Array { .. }) {
                    let key = (id, field.field_index);
                    let mut roots = self.world.statics.lock().unwrap();
                    if let StackFrameValue::Reference(object) = value {
                        roots.insert(key, object);
                    } else {
                        roots.remove(&key);
                    }
                }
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
