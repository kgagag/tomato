use super::{Class, Metaspace, Type, OBJECT};
use crate::classloader::{class_loader::read_class_file, loader::Loader};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};
use Type::*;

struct Header {
    parent: Option<Rc<str>>,
    interface: bool,
}

impl Header {
    fn from(class: &Class) -> Self {
        Self {
            parent: class
                .class_name_at(class.super_class)
                .map(|s| s.as_str().into()),
            interface: class.is_interface(),
        }
    }
}

// 只查询继承关系，不注册新类、不执行 <clinit>。缓存仅在验证这个类时有效。
pub(super) struct Hierarchy<'a> {
    pub class: &'a Class,
    space: &'a Metaspace,
    headers: RefCell<HashMap<String, Option<Header>>>,
}

impl<'a> Hierarchy<'a> {
    pub fn new(class: &'a Class, space: &'a Metaspace) -> Self {
        Self {
            class,
            space,
            headers: RefCell::default(),
        }
    }

    fn header(&self, name: &str) -> Option<Header> {
        if name == self.class.class_name {
            return Some(Header::from(self.class));
        }
        let loader = self.class.loader;
        if let Some(id) = self.space.loaded(loader, name) {
            return Some(Header::from(&self.space.classes[id]));
        }
        // 自定义加载器可能重写 loadClass，不能借用应用同名类的类型信息。
        if matches!(loader, Loader::User(_)) && !name.starts_with("java/") {
            return None;
        }
        read_class_file(&name.to_owned())
            .ok()
            .map(|c| Header::from(&c))
    }

    fn info(&self, name: &str) -> Option<(bool, Option<Rc<str>>)> {
        if name == OBJECT {
            return Some((false, None));
        }
        let mut headers = self.headers.borrow_mut();
        if !headers.contains_key(name) {
            headers.insert(name.to_owned(), self.header(name));
        }
        headers
            .get(name)?
            .as_ref()
            .map(|h| (h.interface, h.parent.clone()))
    }

    pub fn assignable(&self, from: &str, to: &str) -> bool {
        if from == to || to == OBJECT {
            return true;
        }
        if to.starts_with('[') {
            return match (component(from), component(to)) {
                (Some(a), Some(b)) => self.assignable(a, b),
                _ => false,
            };
        }
        // Java 8 验证器允许接口接收引用，实际实现关系由调用指令检查。
        // 尚未解析的符号留给对应的加载器，不能在这里触发用户代码。
        if !matches!(self.info(to), Some((false, _))) {
            return true;
        }
        if from.starts_with('[') {
            return false;
        }
        let mut name = Rc::<str>::from(from);
        let mut seen = HashSet::new();
        while seen.insert(name.clone()) {
            let Some((_, parent)) = self.info(&name) else {
                return true;
            };
            let Some(parent) = parent else {
                return false;
            };
            if &*parent == to {
                return true;
            }
            name = parent;
        }
        false
    }

    pub fn common(&self, a: &Type, b: &Type) -> Type {
        if a == b {
            return a.clone();
        }
        if !a.is_reference() || !b.is_reference() {
            return Top;
        }
        if *a == Null {
            return b.clone();
        }
        if *b == Null {
            return a.clone();
        }
        let (Ref(x), Ref(y)) = (a, b) else {
            unreachable!()
        };
        if let (Some(x), Some(y)) = (component(x), component(y)) {
            if let Ref(c) = self.common(&Type::reference(x), &Type::reference(y)) {
                return Ref(if c.starts_with('[') {
                    format!("[{c}")
                } else {
                    format!("[L{c};")
                }
                .into());
            }
        }
        if x.starts_with('[') || y.starts_with('[') {
            return Type::reference(OBJECT);
        }
        let mut candidate = x.clone();
        let mut seen = HashSet::new();
        while seen.insert(candidate.clone()) {
            let Some((interface, parent)) = self.info(&candidate) else {
                break;
            };
            if !interface && self.assignable(y, &candidate) {
                return Ref(candidate);
            }
            let Some(parent) = parent else {
                break;
            };
            candidate = parent;
        }
        Type::reference(OBJECT)
    }
}

pub(super) fn component(array: &str) -> Option<&str> {
    let desc = array.strip_prefix('[')?;
    if desc.starts_with('[') {
        Some(desc)
    } else {
        desc.strip_prefix('L')?.strip_suffix(';')
    }
}
