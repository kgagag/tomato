use super::access;
use super::opcode_instanceof::{matches_descriptor, matches_reference};
use std::collections::{HashMap, HashSet};

use crate::{
    classfile::class::{
        ConstantPoolInfo as Cp, InitState, MethodAccessFlag, MethodIndex, MethodInfo,
        ParameterLayout,
    },
    classloader::class_loader,
    common::{
        error::{ClassChangeType, Exception, JvmError, Throwable},
        stack_frame::{push_stack_frame, StackFrame},
        value::StackFrameValue,
    },
    native::native::run_native,
    runtime::{heap::Heap, metaspace::Metaspace},
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Virtual,
    Interface,
    Special,
    Static,
}

fn method_ref<'a>(
    frame: &StackFrame,
    metaspace: &'a Metaspace,
    kind: Kind,
    index: usize,
) -> Result<(&'a String, &'a String, &'a String, bool), Throwable> {
    let class = &metaspace.classes[frame.class];
    let invalid = || {
        JvmError::class_format(
            &class.class_name,
            "Invalid method reference",
            Some(frame.pc as u32),
        )
    };
    let pool = &class.constant_pool;
    let (owner, signature, interface) = match pool.get(index) {
        Some(Cp::Methodref(owner, signature)) if kind != Kind::Interface => {
            (owner, signature, false)
        }
        // Java 8 的静态接口方法和 Interface.super.method() 也使用 InterfaceMethodref。
        Some(Cp::InterfaceMethodref(owner, signature)) if kind != Kind::Virtual => {
            (owner, signature, true)
        }
        _ => return Err(invalid().into()),
    };
    let owner = class.class_name_at(*owner).ok_or_else(invalid)?;
    let Some(Cp::NameAndType(name, desc)) = pool.get(*signature as usize) else {
        return Err(invalid().into());
    };
    let (Some(Cp::Utf8(name)), Some(Cp::Utf8(desc))) =
        (pool.get(*name as usize), pool.get(*desc as usize))
    else {
        return Err(invalid().into());
    };
    if name == "<clinit>" || (name == "<init>" && (kind != Kind::Special || interface)) {
        return Err(frame.verify_error("Invalid initializer invocation"));
    }
    Ok((owner, name, desc, interface))
}

// 只有类及其父类都没有实现时才搜索接口。子接口的声明会遮蔽父接口的声明。
fn default_owner(
    receiver: &str,
    name: &str,
    descriptor: &str,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<Option<String>, Throwable> {
    let mut pending = Vec::new();
    let mut class = &metaspace.classes[metaspace.class_map[receiver]];
    loop {
        pending.extend(class.interface_names());
        if class.super_class_name.is_empty() {
            break;
        }
        class = &metaspace.classes[class.super_class_id];
    }

    let mut parents = HashMap::new();
    let mut defaults = Vec::new();
    let mut shadowed = Vec::new();
    while let Some(owner) = pending.pop() {
        if parents.contains_key(&owner) {
            continue;
        }
        let interface = class_loader::find_class(&owner, stack, heap, metaspace)?;
        let supers = interface.interface_names();
        let pool = &interface.constant_pool;
        if let Some(method) = interface.method_info.iter().find(|m| {
            !MethodAccessFlag::Private.is_set(m.access_flag)
                && !MethodAccessFlag::Static.is_set(m.access_flag)
                && matches!(&pool[m.name_index as usize], Cp::Utf8(n) if n == name)
                && matches!(&pool[m.descriptor_index as usize], Cp::Utf8(d) if d == descriptor)
        }) {
            shadowed.extend(supers.iter().cloned());
            if !MethodAccessFlag::Abstract.is_set(method.access_flag) {
                defaults.push(owner.clone());
            }
        }
        pending.extend(supers.iter().cloned());
        parents.insert(owner, supers);
    }

    let mut hidden = HashSet::new();
    while let Some(owner) = shadowed.pop() {
        if hidden.insert(owner.clone()) {
            shadowed.extend(parents[&owner].iter().cloned());
        }
    }
    defaults.retain(|owner| !hidden.contains(owner));
    if defaults.len() > 1 {
        return Err(JvmError::IncompatibleClassChangeError {
            class_name: receiver.to_owned(),
            change_type: ClassChangeType::InterfaceChanged,
            message: format!("Conflicting defaults for {name}{descriptor}"),
        }
        .into());
    }
    Ok(defaults.pop())
}

// 先解析接口声明，再去实际接收者上选择实现。实现类的同名方法不能代替接口声明。
pub(crate) fn resolve_interface_method(
    owner: &String,
    name: &str,
    descriptor: &str,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let mut pending = vec![owner.clone()];
    let mut visited = HashSet::new();
    while let Some(current) = pending.pop() {
        let class = class_loader::find_class(&current, stack, heap, space)?;
        if !visited.insert(class.id) {
            continue;
        }
        if let Some(method) = class
            .method_info
            .iter()
            .find(|m| m.method_name == name && m.descriptor == descriptor)
        {
            if !MethodAccessFlag::Static.is_set(method.access_flag) {
                return Ok(());
            }
            if &current == owner {
                return Err(JvmError::IncompatibleClassChangeError {
                    class_name: owner.clone(),
                    change_type: ClassChangeType::StaticNonStaticChanged,
                    message: name.into(),
                }
                .into());
            }
        }
        pending.extend(class.interface_names());
        if !class.is_interface() && !class.super_class_name.is_empty() {
            pending.push(class.super_class_name.clone());
        }
    }
    // 接口也能调用 Object 声明的 public 实例方法。
    let object = class_loader::find_class(&"java/lang/Object".into(), stack, heap, space)?;
    if object.method_info.iter().any(|m| {
        m.method_name == name
            && m.descriptor == descriptor
            && MethodAccessFlag::Public.is_set(m.access_flag)
            && !MethodAccessFlag::Static.is_set(m.access_flag)
    }) {
        return Ok(());
    }
    Err(JvmError::NoSuchMethodError {
        class_name: owner.clone(),
        method_name: name.into(),
        method_descriptor: Some(descriptor.into()),
        message: "Interface method not found".into(),
    }
    .into())
}

// 从实际类向上查找。private 和 static 方法不能重写父类方法，也不能实现接口方法。
fn implementations<'a: 'b, 'b>(
    space: &'a Metaspace,
    receiver: &str,
    name: &'b str,
    descriptor: &'b str,
) -> impl Iterator<Item = &'a MethodInfo> + 'b {
    let class = &space.classes[space.class_map[receiver]];
    std::iter::successors(Some(class), |c| {
        (!c.super_class_name.is_empty()).then(|| &space.classes[c.super_class_id])
    })
    .filter_map(move |c| space.get_method_from_pool(&c.class_name, name, descriptor))
    .filter(|m| {
        !MethodAccessFlag::Private.is_set(m.access_flag)
            && !MethodAccessFlag::Static.is_set(m.access_flag)
    })
}

// 反射调用和 invokevirtual 都从原声明出发。
pub(crate) fn select_override<'a>(
    space: &'a Metaspace,
    receiver: &str,
    resolved: &'a MethodInfo,
) -> &'a MethodInfo {
    if receiver == resolved.class_name || MethodAccessFlag::Private.is_set(resolved.access_flag) {
        return resolved;
    }
    let visible = |m: &MethodInfo| {
        MethodAccessFlag::Public.is_set(m.access_flag)
            || MethodAccessFlag::Protected.is_set(m.access_flag)
    };
    let mut methods = implementations(space, receiver, &resolved.method_name, &resolved.descriptor);
    if visible(resolved) {
        return methods.next().unwrap_or(resolved);
    }

    // 包级方法沿继承链从父到子判断。中间类可以把访问权限扩大到 protected 或 public。
    let candidates: Vec<_> = methods
        .take_while(|m| m.class_id != resolved.class_id)
        .collect();
    let mut selected = resolved;
    for method in candidates.into_iter().rev() {
        if visible(selected) || access::same_package(&selected.class_name, &method.class_name) {
            selected = method;
        }
    }
    selected
}

fn invoke(
    kind: Kind,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last().unwrap();
    let caller = frame.class;
    let Some(&[_, hi, lo, ref tail @ ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated invocation"));
    };
    if kind == Kind::Interface && !matches!(tail, [1..=255, 0, ..]) {
        return Err(frame.verify_error("Invalid invokeinterface operands"));
    }
    let cp_index = u16::from_be_bytes([hi, lo]) as usize;
    // 同一常量池项的参数布局固定，接收者和实际传入的引用仍需逐次检查。
    if !matches!(
        metaspace.classes[caller].parameter_layouts.get(cp_index),
        Some(Some(_))
    ) {
        let (_, _, descriptor, _) = method_ref(frame, metaspace, kind, cp_index)?;
        let layout = parameter_layout(descriptor)
            .ok_or_else(|| frame.verify_error("Invalid invocation descriptor"))?;
        let class = &mut metaspace.classes[caller];
        class
            .parameter_layouts
            .resize_with(class.constant_pool.len(), || None);
        class.parameter_layouts[cp_index] = Some(Box::new(layout));
    }
    let layout = metaspace.classes[caller].parameter_layouts[cp_index]
        .as_ref()
        .unwrap();
    let (owner, name, descriptor, interface) = method_ref(frame, metaspace, kind, cp_index)?;
    let is_static = kind == Kind::Static;
    // invokeinterface 的计数还包含 this 和 long、double 占用的第二个槽。
    if kind == Kind::Interface && usize::from(frame.code[frame.pc + 3]) != layout.slots + 1 {
        return Err(frame.verify_error("Incorrect invokeinterface argument count"));
    }
    let start = frame
        .op_stack
        .len()
        .checked_sub(layout.parameters.len())
        .ok_or_else(|| frame.verify_error("Missing invocation arguments"))?;
    for (arg, range) in frame.op_stack[start..].iter().zip(&layout.parameters) {
        if let StackFrameValue::Reference(id) = arg {
            if !matches_descriptor(*id, &descriptor[range.clone()], heap, metaspace)? {
                return Err(frame.verify_error("Wrong reference argument type"));
            }
        }
    }
    let receiver = if is_static {
        None
    } else {
        match frame.op_stack[..start].last() {
            Some(StackFrameValue::Reference(id)) => Some(*id),
            Some(StackFrameValue::Null) => None,
            _ => return Err(frame.verify_error("Invalid receiver")),
        }
    };
    let array = owner.starts_with('[');
    if array && kind != Kind::Virtual {
        return Err(frame.verify_error("Invalid array method invocation"));
    }
    // 只有虚调用和接口调用按实际类型分派。null、数组和 super 调用仍走下面的检查。
    let receiver_class = match receiver {
        Some(id)
            if matches!(kind, Kind::Virtual | Kind::Interface) && !heap.is_array(id as usize) =>
        {
            let id = heap.get_object_class_id(id as usize)?;
            // 类型与声明完全相同时，下面的声明缓存已经足够。
            (interface || &metaspace.classes[id as usize].class_name != owner).then_some(id)
        }
        _ => None,
    };
    if let Some(id) = receiver_class {
        if let Some(&(last, target)) = metaspace.classes[caller].dispatch_cache.get(&cp_index) {
            if last == id {
                return call(kind, target, stack, heap, metaspace);
            }
        }
    }

    // 命中时直接借用常量池里的类名。只有首次解析可能加载新类，此时先复制符号。
    // 反序列化时，JDK 生成的访问器会调用第一个非 Serializable 父类的无参构造器。
    let serialization_init =
        name == "<init>" && descriptor == "()V" && metaspace.classes[caller].serialization_accessor;
    let cache = &metaspace.classes[caller].resolved_methods;
    let symbols;
    let (owner, name, descriptor, resolved) = if let Some(&Some(index)) = cache.get(cp_index) {
        (owner, name, descriptor, Some(index))
    } else {
        symbols = (owner.clone(), name.clone(), descriptor.clone());
        let (owner, name, descriptor) = &symbols;
        let object;
        let target = if array {
            object = "java/lang/Object".to_owned();
            &object
        } else {
            owner
        };
        let class = class_loader::find_class(target, stack, heap, metaspace)?;
        if !serialization_init {
            access::check_class(&stack.last().unwrap().class_name, class)?;
        }
        if class.is_interface() != interface {
            return Err(JvmError::IncompatibleClassChangeError {
                class_name: owner.clone(),
                change_type: ClassChangeType::InterfaceChanged,
                message: "Method reference does not match declaring type".into(),
            }
            .into());
        }
        let class_id = class.id;
        let index = if kind == Kind::Interface {
            resolve_interface_method(target, name, descriptor, stack, heap, metaspace)?;
            None
        } else if name == "<init>" || (is_static && interface) {
            metaspace.declared_method(target, name, descriptor)
        } else {
            metaspace.lookup_method(class_id, name, descriptor)
        };
        // 只缓存普通 Methodref 的声明。接口调用仍走原来的查找规则。
        if !interface && index.is_some() {
            let class = &mut metaspace.classes[caller];
            if class.resolved_methods.is_empty() {
                class
                    .resolved_methods
                    .resize(class.constant_pool.len(), None);
            }
            class.resolved_methods[cp_index] = index;
        }
        (owner, name, descriptor, index)
    };
    let actual = if let Some(id) = receiver {
        if !matches_reference(id, owner, heap, metaspace)? {
            if kind == Kind::Interface {
                return Err(JvmError::IncompatibleClassChangeError {
                    class_name: owner.clone(),
                    change_type: ClassChangeType::InterfaceChanged,
                    message: "Receiver does not implement interface".into(),
                }
                .into());
            }
            return Err(stack
                .last()
                .unwrap()
                .verify_error("Wrong method receiver class"));
        }
        if heap.is_array(id as usize) {
            Some("java/lang/Object")
        } else {
            let id = heap.get_object_class_id(id as usize)?;
            Some(metaspace.classes[id as usize].class_name.as_str())
        }
    } else {
        None
    };

    let missing = || JvmError::NoSuchMethodError {
        class_name: owner.clone(),
        method_name: name.clone(),
        method_descriptor: Some(descriptor.clone()),
        message: "Method not found".into(),
    };
    let null = || Exception::null_pointer("Null receiver");
    let method = if let Some(index) = resolved {
        let method = metaspace.method_at(index);
        // 数组的 clone 对外是 public，实际实现沿用 Object.clone。
        if !(serialization_init || array && name == "clone") {
            access::check_member(
                stack.last().unwrap(),
                metaspace,
                &method.class_name,
                name,
                method.access_flag,
                "method",
                actual,
            )?;
        }
        if MethodAccessFlag::Static.is_set(method.access_flag) != is_static {
            return Err(JvmError::IncompatibleClassChangeError {
                class_name: method.class_name.clone(),
                change_type: ClassChangeType::StaticNonStaticChanged,
                message: name.clone(),
            }
            .into());
        }
        if is_static {
            if metaspace.classes[method.class_id as usize].init_state == InitState::Initialized {
                method
            } else {
                let declaring = method.class_name.clone();
                class_loader::init_class(&declaring, stack, heap, metaspace)?;
                metaspace.method_at(index)
            }
        } else {
            let receiver = actual.ok_or_else(null)?;
            if kind == Kind::Virtual {
                select_override(metaspace, receiver, method)
            } else {
                method
            }
        }
    } else if is_static || name == "<init>" {
        return Err(missing().into());
    } else {
        // invokevirtual 也能引用类从接口继承的方法。
        let receiver = actual.ok_or_else(null)?;
        let target = if array {
            "java/lang/Object".to_owned()
        } else {
            owner.clone()
        };
        let lookup = if kind == Kind::Special {
            target.clone()
        } else {
            receiver.to_owned()
        };
        let name = name.clone();
        let descriptor = descriptor.clone();
        if kind != Kind::Interface {
            resolve_interface_method(&target, &name, &descriptor, stack, heap, metaspace)?;
        }
        let implementation = implementations(metaspace, &lookup, &name, &descriptor).next();
        if let Some(method) = implementation {
            method
        } else {
            let default = default_owner(&lookup, &name, &descriptor, stack, heap, metaspace)?;
            default
                .and_then(|owner| metaspace.get_method_from_pool(&owner, &name, &descriptor))
                .ok_or_else(|| JvmError::AbstractMethodError {
                    class_name: lookup,
                    method_name: name.clone(),
                    message: descriptor.clone(),
                })?
        }
    };
    if kind == Kind::Interface && !MethodAccessFlag::Public.is_set(method.access_flag) {
        return Err(access::denied(
            &method.class_name,
            &method.method_name,
            "method",
            &stack.last().unwrap().class_name,
        ));
    }
    if MethodAccessFlag::Abstract.is_set(method.access_flag) {
        return Err(JvmError::AbstractMethodError {
            class_name: method.class_name.clone(),
            method_name: method.method_name.clone(),
            message: method.descriptor.clone(),
        }
        .into());
    }

    let target = MethodIndex {
        class_id: method.class_id,
        method_id: method.method_id,
    };
    // 权限、接收者类型和方法检查都通过后，才记录本次分派结果。
    if let Some(id) = receiver_class {
        metaspace.classes[caller]
            .dispatch_cache
            .insert(cp_index, (id, target));
    }
    call(kind, target, stack, heap, metaspace)
}

fn call(
    kind: Kind,
    target: MethodIndex,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let method = metaspace.method_at(target);
    let frame = stack.last_mut().unwrap();
    frame.pc += if kind == Kind::Interface { 5 } else { 3 };
    if MethodAccessFlag::Native.is_set(method.access_flag) {
        return run_native(&method.clone(), stack, heap, metaspace);
    }
    push_stack_frame(stack, method)
}

pub fn invokevirtual(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    invoke(Kind::Virtual, stack, heap, metaspace)
}

pub fn invokeinterface(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    invoke(Kind::Interface, stack, heap, metaspace)
}

pub fn invokespecial(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    invoke(Kind::Special, stack, heap, metaspace)
}

pub fn invokestatic(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    invoke(Kind::Static, stack, heap, metaspace)
}

// 返回一个完整类型的描述符和余下的字符串，不为每次调用分配参数列表。
fn next_type(input: &str) -> Option<(&str, &str)> {
    let base = input.trim_start_matches('[');
    let width = match base.as_bytes().first()? {
        b'L' => base.find(';').filter(|&i| i > 1)? + 1,
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' => 1,
        _ => return None,
    };
    Some(input.split_at(input.len() - base.len() + width))
}

fn parameter_layout(descriptor: &str) -> Option<ParameterLayout> {
    let mut rest = descriptor.strip_prefix('(')?;
    let mut parameters = Vec::new();
    let mut slots = 0;
    while !rest.starts_with(')') {
        let (ty, next) = next_type(rest)?;
        let start = descriptor.len() - rest.len();
        parameters.push(start..start + ty.len());
        rest = next;
        slots += if matches!(ty, "J" | "D") { 2 } else { 1 };
    }
    let result = &rest[1..];
    if result != "V" && !next_type(result)?.1.is_empty() {
        return None;
    }
    Some(ParameterLayout { slots, parameters })
}

pub fn get_parameter_count(descriptor: &str) -> usize {
    parameter_layout(descriptor).map_or(0, |layout| layout.parameters.len())
}
