//! 定义加载器属于 Class。发起加载的加载器也可以通过委派得到同一个 class_id。
use super::class_loader::{bootstrap_jar, find_class};
use crate::{
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::{create_stack_frame, StackFrame},
        value::StackFrameValue::{self, Null, Reference},
    },
    interpreter::instructions::op_code::call_loader,
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};
use std::collections::HashMap;

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Loader {
    #[default]
    Bootstrap,
    Application,
    User(u32),
}

impl Loader {
    pub fn system(space: &Metaspace) -> StackFrameValue {
        let Some(&id) = space.class_map.read().unwrap().get("java/lang/ClassLoader") else {
            return Null;
        };
        *space.classes[id].field_info["scl"].value.lock().unwrap()
    }

    pub fn from_object(value: StackFrameValue, space: &Metaspace) -> Self {
        match value {
            Reference(id) if Self::system(space) != Reference(id) => Self::User(id),
            Reference(_) => Self::Application,
            _ => Self::Bootstrap,
        }
    }

    pub fn object(self, space: &Metaspace) -> StackFrameValue {
        match self {
            Self::Bootstrap => Null,
            Self::Application => Self::system(space),
            Self::User(id) => Reference(id),
        }
    }

    pub fn namespace(self) -> u32 {
        match self {
            Self::User(id) => id,
            _ => 0,
        }
    }
}

pub(crate) fn element(name: &str) -> Option<&str> {
    if name.starts_with('[') {
        name.trim_start_matches('[')
            .strip_prefix('L')?
            .strip_suffix(';')
    } else if crate::interpreter::instructions::opcode_instanceof::primitive(name) {
        None
    } else {
        Some(name)
    }
}

// 同一字段或方法签名跨越加载器时，两边必须把签名里的引用类型解析到同一个类。
// 先建立约束，不为尚未使用的参数提前加载类。后续定义、委派也检查该约束。
#[derive(Debug, Default)]
pub(crate) struct LoaderTable {
    pub initiated: HashMap<u32, HashMap<String, usize>>,
    groups: HashMap<String, Vec<Vec<u32>>>,
}

impl LoaderTable {
    fn get(&self, builtins: &HashMap<String, usize>, ns: u32, name: &str) -> Option<usize> {
        if ns == 0 {
            builtins.get(name).copied()
        } else {
            self.initiated.get(&ns)?.get(name).copied()
        }
    }

    fn conflict(name: &str) -> Throwable {
        JvmError::LinkageError(format!("Loader constraint violation for {name}")).into()
    }

    pub fn check(
        &self,
        builtins: &HashMap<String, usize>,
        ns: u32,
        name: &str,
        id: usize,
    ) -> Result<(), Throwable> {
        if let Some(group) = self
            .groups
            .get(name)
            .and_then(|groups| groups.iter().find(|g| g.contains(&ns)))
        {
            if group
                .iter()
                .any(|&other| self.get(builtins, other, name).is_some_and(|c| c != id))
            {
                return Err(Self::conflict(name));
            }
        }
        Ok(())
    }

    fn join(
        &mut self,
        builtins: &HashMap<String, usize>,
        a: u32,
        b: u32,
        name: &str,
    ) -> Result<(), Throwable> {
        let mut merged = vec![a, b];
        if let Some(groups) = self.groups.get(name) {
            for group in groups {
                if group.contains(&a) && group.contains(&b) {
                    return Ok(());
                }
                if group.contains(&a) || group.contains(&b) {
                    merged.extend(group.iter().filter(|&&n| n != a && n != b));
                }
            }
        }
        let mut ids = merged.iter().filter_map(|&ns| self.get(builtins, ns, name));
        if let Some(id) = ids.next() {
            if ids.any(|other| other != id) {
                return Err(Self::conflict(name));
            }
        }
        let groups = self.groups.entry(name.to_owned()).or_default();
        groups.retain(|g| !g.contains(&a) && !g.contains(&b));
        groups.push(merged);
        Ok(())
    }
}

impl Metaspace {
    pub(crate) fn constrain(
        &self,
        caller: usize,
        owner: usize,
        descriptor: &str,
    ) -> Result<(), Throwable> {
        let a = self.classes[caller].loader.namespace();
        let b = self.classes[owner].loader.namespace();
        if a == b || !descriptor.contains('L') {
            return Ok(());
        }
        let builtins = self.class_map.read().unwrap();
        let mut loaders = self.loaders.write().unwrap();
        for ty in descriptor.split_terminator(';') {
            if let Some((_, name)) = ty.split_once('L') {
                loaders.join(&builtins, a, b, name)?;
            }
        }
        Ok(())
    }

    pub(crate) fn loaded(&self, loader: Loader, name: &str) -> Option<usize> {
        match loader {
            Loader::User(id) => self
                .loaders
                .read()
                .unwrap()
                .initiated
                .get(&id)?
                .get(name)
                .copied(),
            _ => self.class_map.read().unwrap().get(name).copied(),
        }
    }

    pub(crate) fn mirror_class(&self, mirror: u32, heap: &Heap) -> Option<usize> {
        self.loaded(heap.mirror_loader(mirror), &heap.mirror_name(mirror)?)
    }
}

// Class.forName 指定的加载器可能重写 loadClass。不要在这里手写 parent 链，
// 父优先、子优先、findClass、并发加载锁都交给 Java 的实现。
pub(crate) fn load(
    loader: Loader,
    name: &String,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<usize, Throwable> {
    let missing = || Exception::class_not_found(name.replace('/', "."), name);
    if let Some(id) = space.loaded(loader, name) {
        if loader == Loader::Bootstrap && space.classes[id].loader != Loader::Bootstrap {
            return Err(missing().into());
        }
        return Ok(id);
    }
    let Loader::User(object) = loader else {
        if loader == Loader::Bootstrap && bootstrap_jar(name).is_none() {
            return Err(missing().into());
        }
        return Ok(find_class(name, stack, heap, space)?.id);
    };
    let receiver = heap.get_object_class_id(object as usize)? as usize;
    let desc = "(Ljava/lang/String;)Ljava/lang/Class;";
    let mut frame = space
        .lookup_method(receiver, "loadClass", desc)
        .and_then(|index| create_stack_frame(space.method_at(index)))
        .ok_or_else(|| JvmError::no_such_method("java/lang/ClassLoader", "loadClass", desc))?;
    frame.thread_object = stack
        .last()
        .map_or_else(|| space.threads.main_id(), |f| f.thread_object);
    let binary = java::create_string_object(name.replace('/', "."), stack, heap, space)?;
    frame.store_local(0, Reference(object))?;
    frame.store_local(1, Reference(binary))?;
    let mirror = call_loader(frame, stack, heap, space)?.ok_or_else(missing)?;
    let id = space
        .mirror_class(mirror, heap)
        .filter(|&id| &space.classes[id].class_name == name)
        .ok_or_else(missing)?;
    let builtins = space.class_map.read().unwrap();
    let mut loaders = space.loaders.write().unwrap();
    loaders.check(&builtins, object, name, id)?;
    let classes = loaders.initiated.entry(object).or_default();
    if *classes.entry(name.clone()).or_insert(id) != id {
        return Err(JvmError::LinkageError(format!("Conflicting definition of {name}")).into());
    }
    heap.class_pool.lock().unwrap().entry(loader).or_default();
    Ok(id)
}

// 字节码中的符号引用由引用方的定义加载器解析。加载失败在此转换成链接错误。
pub(crate) fn resolve(
    loader: Loader,
    name: &String,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<usize, Throwable> {
    if !matches!(loader, Loader::User(_)) {
        return Ok(find_class(name, stack, heap, space)?.id);
    }
    load(loader, name, stack, heap, space).map_err(|error| match error {
        Throwable::Exception(Exception::ClassNotFoundException { .. }) => {
            JvmError::no_class_def_found(name, "Class not found", None).into()
        }
        Throwable::JavaObject(id) => {
            let class = heap.get_class(id) as usize;
            if space.classes[class].class_name == "java/lang/ClassNotFoundException"
                || space.is_subclass_of(class, "java/lang/ClassNotFoundException")
            {
                crate::exception::missing_dependency(name, id, stack, heap, space)
            } else {
                error
            }
        }
        _ => error,
    })
}

// 子类可能只实现接口，尚未发生任何调用。链接时就要检查重写方法的签名。
pub(crate) fn link_overrides(
    id: usize,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    use crate::classfile::class::MethodAccessFlag as Flag;
    if !matches!(space.classes[id].loader, Loader::User(_)) {
        return Ok(());
    }
    let mut pending = vec![id];
    let mut seen = std::collections::HashSet::new();
    while let Some(parent) = pending.pop() {
        if !seen.insert(parent) {
            continue;
        }
        pending.extend(interfaces(parent, stack, heap, space)?);
        let class = &space.classes[parent];
        if !class.super_class_name.is_empty() {
            pending.push(class.super_class_id);
        }
        if parent == id {
            continue;
        }
        for method in &class.method_info {
            let flags = method.access_flag;
            if method.method_name.starts_with('<')
                || Flag::Static.is_set(flags)
                || !(Flag::Public.is_set(flags) || Flag::Protected.is_set(flags))
                || !method.descriptor.contains('L')
            {
                continue;
            }
            if let Some(target) = space.lookup_method(id, &method.method_name, &method.descriptor) {
                if !Flag::Static.is_set(space.method_at(target).access_flag)
                    && !Flag::Private.is_set(space.method_at(target).access_flag)
                {
                    space.constrain(target.class_id as usize, parent, &method.descriptor)?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn interfaces(
    id: usize,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<Vec<usize>, Throwable> {
    let loader = space.classes[id].loader;
    space.classes[id]
        .interface_names()
        .iter()
        .map(|name| resolve(loader, name, stack, heap, space))
        .collect()
}
