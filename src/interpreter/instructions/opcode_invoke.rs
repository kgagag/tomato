use super::access;
use super::opcode_instanceof::{descriptor_in, matches_in};
use std::collections::{HashMap, HashSet};

use crate::{
    classfile::class::{
        ConstantPoolInfo as Cp, InvocationKind as Kind, MethodAccessFlag, MethodIndex, MethodInfo,
        ParameterLayout,
    },
    classloader::{class_loader, loader},
    common::{
        error::{ClassChangeType, Exception, JvmError, Throwable},
        stack_frame::{push_stack_frame, StackFrame},
        value::StackFrameValue,
    },
    native::native::run_shared_native,
    runtime::{heap::Heap, metaspace::Metaspace},
};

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
pub(crate) fn select_default_method(
    receiver: usize,
    name: &str,
    descriptor: &str,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<MethodIndex, Throwable> {
    let mut pending = Vec::new();
    let mut id = receiver;
    loop {
        pending.extend(loader::interfaces(id, stack, heap, metaspace)?);
        let class = &metaspace.classes[id];
        if class.super_class_name.is_empty() {
            break;
        }
        id = class.super_class_id;
    }

    let mut parents = HashMap::new();
    let mut defaults = Vec::new();
    let mut shadowed = Vec::new();
    while let Some(owner) = pending.pop() {
        if parents.contains_key(&owner) {
            continue;
        }
        let supers = loader::interfaces(owner, stack, heap, metaspace)?;
        let interface = &metaspace.classes[owner];
        let pool = &interface.constant_pool;
        if let Some(method) = interface.method_info.iter().find(|m| {
            !MethodAccessFlag::Private.is_set(m.access_flag)
                && !MethodAccessFlag::Static.is_set(m.access_flag)
                && matches!(&pool[m.name_index as usize], Cp::Utf8(n) if n == name)
                && matches!(&pool[m.descriptor_index as usize], Cp::Utf8(d) if d == descriptor)
        }) {
            shadowed.extend(supers.iter().cloned());
            if !MethodAccessFlag::Abstract.is_set(method.access_flag) {
                defaults.push(MethodIndex {
                    class_id: method.class_id,
                    method_id: method.method_id,
                });
            }
        }
        pending.extend(supers.iter().cloned());
        parents.insert(owner, supers);
    }

    let mut hidden = HashSet::new();
    while let Some(owner) = shadowed.pop() {
        if hidden.insert(owner) {
            shadowed.extend(parents[&owner].iter().cloned());
        }
    }
    defaults.retain(|index| !hidden.contains(&(index.class_id as usize)));
    if defaults.len() > 1 {
        return Err(JvmError::IncompatibleClassChangeError {
            class_name: metaspace.classes[receiver].class_name.clone(),
            change_type: ClassChangeType::InterfaceChanged,
            message: format!("Conflicting defaults for {name}{descriptor}"),
        }
        .into());
    }
    defaults.pop().ok_or_else(|| {
        JvmError::AbstractMethodError {
            class_name: metaspace.classes[receiver].class_name.clone(),
            method_name: name.to_owned(),
            message: descriptor.to_owned(),
        }
        .into()
    })
}

// 先解析接口声明，再去实际接收者上选择实现。实现类的同名方法不能代替接口声明。
pub(crate) fn resolve_interface_method(
    owner: usize,
    name: &str,
    descriptor: &str,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let mut pending = vec![owner];
    let mut visited = HashSet::new();
    while let Some(current) = pending.pop() {
        let class = &space.classes[current];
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
            if current == owner {
                return Err(JvmError::IncompatibleClassChangeError {
                    class_name: space.classes[owner].class_name.clone(),
                    change_type: ClassChangeType::StaticNonStaticChanged,
                    message: name.into(),
                }
                .into());
            }
        }
        if !class.is_interface() && !class.super_class_name.is_empty() {
            pending.push(class.super_class_id);
        }
        pending.extend(loader::interfaces(current, stack, heap, space)?);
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
        class_name: space.classes[owner].class_name.clone(),
        method_name: name.into(),
        method_descriptor: Some(descriptor.into()),
        message: "Interface method not found".into(),
    }
    .into())
}

// 从指定类向上查找同名、同描述符的实例方法。
fn instance_methods<'a: 'b, 'b>(
    space: &'a Metaspace,
    receiver: usize,
    name: &'b str,
    descriptor: &'b str,
) -> impl Iterator<Item = &'a MethodInfo> + 'b {
    let class = &space.classes[receiver];
    std::iter::successors(Some(class), |c| {
        (!c.super_class_name.is_empty()).then(|| &space.classes[c.super_class_id])
    })
    .filter_map(move |c| {
        space
            .declared_method(c.id, name, descriptor)
            .map(|index| space.method_at(index))
    })
    .filter(|m| !MethodAccessFlag::Static.is_set(m.access_flag))
}

// 反射调用和 invokevirtual 都从原声明出发。
pub(crate) fn select_override<'a>(
    space: &'a Metaspace,
    receiver: usize,
    resolved: &'a MethodInfo,
) -> &'a MethodInfo {
    if receiver == resolved.class_id as usize
        || MethodAccessFlag::Private.is_set(resolved.access_flag)
    {
        return resolved;
    }
    let visible = |m: &MethodInfo| {
        MethodAccessFlag::Public.is_set(m.access_flag)
            || MethodAccessFlag::Protected.is_set(m.access_flag)
    };
    let mut methods =
        instance_methods(space, receiver, &resolved.method_name, &resolved.descriptor)
            .filter(|m| !MethodAccessFlag::Private.is_set(m.access_flag));
    if visible(resolved) {
        return methods.next().unwrap_or(resolved);
    }

    // 包级方法沿继承链从父到子判断。中间类可以把访问权限扩大到 protected 或 public。
    let candidates: Vec<_> = methods
        .take_while(|m| m.class_id != resolved.class_id)
        .collect();
    let mut selected = resolved;
    for method in candidates.into_iter().rev() {
        if visible(selected)
            || access::same_package(
                &space.classes[selected.class_id as usize],
                &space.classes[method.class_id as usize],
            )
        {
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
    let layout = if let Some(layout) = metaspace
        .classes
        .cache(caller)
        .parameter_layouts
        .get(cp_index)
    {
        layout
    } else {
        let (_, _, descriptor, _) = method_ref(frame, metaspace, kind, cp_index)?;
        let layout = parameter_layout(descriptor)
            .ok_or_else(|| frame.verify_error("Invalid invocation descriptor"))?;
        metaspace
            .classes
            .cache_mut(caller)
            .parameter_layouts
            .insert(cp_index, layout);
        metaspace
            .classes
            .cache(caller)
            .parameter_layouts
            .get(cp_index)
            .unwrap()
    };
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
    let receiver = if is_static {
        None
    } else {
        match frame.op_stack[..start].last() {
            Some(StackFrameValue::Reference(id)) => Some(*id),
            Some(StackFrameValue::Null) => None,
            _ => return Err(frame.verify_error("Invalid receiver")),
        }
    };
    // null 和数组不走实例缓存。静态调用始终检查声明类的初始化状态。
    let receiver_class = receiver.and_then(|id| heap.instance_class(id));
    let tiered = metaspace.jit.as_ref().is_some_and(|j| j.tiered);
    let site = (frame.method_id, frame.pc);
    let cached = if is_static {
        layout.static_target.filter(|target| {
            metaspace.classes[target.class_id as usize]
                .init
                .initialized()
        })
    } else {
        // 普通 JIT 依靠 last_call 的最新接收者选内联目标，不能跳过它的更新。
        match layout.last_call {
            Some((op, id, target)) if op == kind && Some(id) == receiver_class => Some(target),
            _ if tiered => receiver_class.and_then(|id| {
                if let Some((op, prev, target)) = layout.previous_call {
                    if op == kind && id == prev {
                        return Some(target);
                    }
                }
                metaspace
                    .classes
                    .cache(caller)
                    .dispatch
                    .get(&(cp_index, kind, id))
                    .copied()
            }),
            _ => None,
        }
    };
    if let Some(target) = cached {
        if layout.has_reference_args {
            let descriptor = &metaspace.method_at(target).descriptor;
            check_reference_arguments(frame, layout, descriptor, heap, metaspace)?;
        }
        if tiered {
            if let Some(id) = receiver_class {
                metaspace
                    .classes
                    .cache_mut(caller)
                    .profiles
                    .entry(site)
                    .or_default()
                    .record(kind, id, target);
            }
        }
        return call(kind, target, receiver_class, stack, heap, metaspace);
    }

    let target = resolve_target(
        kind,
        cp_index,
        receiver,
        receiver_class,
        stack,
        heap,
        metaspace,
    )?;
    let layout = metaspace
        .classes
        .cache_mut(caller)
        .parameter_layouts
        .get_mut(cp_index)
        .unwrap();
    if is_static {
        layout.static_target = Some(target);
    } else if let Some(id) = receiver_class {
        layout.previous_call = layout.last_call;
        layout.last_call = Some((kind, id, target));
        if tiered {
            let resolution = metaspace.classes.cache_mut(caller);
            resolution.dispatch.insert((cp_index, kind, id), target);
            resolution
                .profiles
                .entry(site)
                .or_default()
                .record(kind, id, target);
        }
    }
    call(kind, target, receiver_class, stack, heap, metaspace)
}

// 即使同一条指令连续命中缓存，传入的对象也可能不同。
#[inline]
fn check_reference_arguments(
    frame: &StackFrame,
    layout: &ParameterLayout,
    descriptor: &str,
    heap: &Heap,
    metaspace: &Metaspace,
) -> Result<(), Throwable> {
    let start = frame.op_stack.len() - layout.parameters.len();
    for (arg, range) in frame.op_stack[start..].iter().zip(&layout.parameters) {
        if let StackFrameValue::Reference(id) = arg {
            if !descriptor_in(
                *id,
                &descriptor[range.clone()],
                metaspace.classes[frame.class].loader,
                heap,
                metaspace,
            )? {
                return Err(frame.verify_error("Wrong reference argument type"));
            }
        }
    }
    Ok(())
}

// 只有缓存未命中时才从常量池取方法名和描述符，并根据接收者选择实现。
#[cold]
#[inline(never)]
fn resolve_target(
    kind: Kind,
    cp_index: usize,
    receiver: Option<u32>,
    receiver_class: Option<u32>,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<MethodIndex, Throwable> {
    let frame = stack.last().unwrap();
    let caller = frame.class;
    let layout = metaspace
        .classes
        .cache(caller)
        .parameter_layouts
        .get(cp_index)
        .unwrap();
    let (owner, name, descriptor, interface) = method_ref(frame, metaspace, kind, cp_index)?;
    check_reference_arguments(frame, layout, descriptor, heap, metaspace)?;
    let is_static = kind == Kind::Static;
    let array = owner.starts_with('[');
    if array && kind != Kind::Virtual {
        return Err(frame.verify_error("Invalid array method invocation"));
    }
    // 反序列化时，JDK 生成的访问器会调用第一个非 Serializable 父类的无参构造器。
    let serialization_init =
        name == "<init>" && descriptor == "()V" && metaspace.classes[caller].serialization_accessor;
    let known_interface = kind == Kind::Interface && layout.interface_resolved;
    let symbols;
    let (owner, name, descriptor, resolved) = if known_interface {
        (owner, name, descriptor, None)
    } else if let Some(index) = layout.declared {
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
        let class_id = loader::resolve(
            metaspace.classes[caller].loader,
            target,
            stack,
            heap,
            metaspace,
        )?;
        let class = &metaspace.classes[class_id];
        if !serialization_init {
            access::check_class(&metaspace.classes[caller], class)?;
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
            None
        } else if name == "<init>" || (is_static && interface) {
            metaspace.declared_method(class_id, name, descriptor)
        } else {
            metaspace.lookup_method(class_id, name, descriptor)
        };
        // 类也可能从接口继承方法。先确认声明存在，再判断接收者是否为 null。
        if index.is_none() && !is_static && name != "<init>" {
            resolve_interface_method(class_id, name, descriptor, stack, heap, metaspace)?;
            if kind == Kind::Interface {
                metaspace
                    .classes
                    .cache_mut(caller)
                    .parameter_layouts
                    .get_mut(cp_index)
                    .unwrap()
                    .interface_resolved = true;
            }
        }
        metaspace.constrain(
            caller,
            index.map_or(class_id, |m| m.class_id as usize),
            descriptor,
        )?;
        // 普通 Methodref 缓存声明位置，重写方法仍按接收者选择。
        if !interface && index.is_some() {
            metaspace
                .classes
                .cache_mut(caller)
                .parameter_layouts
                .get_mut(cp_index)
                .unwrap()
                .declared = index;
        }
        (owner, name, descriptor, index)
    };
    let actual = if let Some(id) = receiver {
        if !matches_in(id, owner, metaspace.classes[caller].loader, heap, metaspace)? {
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
        if let Some(class_id) = receiver_class {
            Some(class_id as usize)
        } else {
            Some(metaspace.class_id("java/lang/Object"))
        }
    } else {
        None
    };

    // Java 8 的 super 调用从调用者的直接父类开始选方法。
    // 常量池已经指向直接父类时无需重查，构造器和接口调用保留原目标。
    let current = &metaspace.classes[caller];
    let super_start = (kind == Kind::Special
        && name != "<init>"
        && !interface
        && &current.super_class_name != owner
        && metaspace
            .loaded(current.loader, owner)
            .is_some_and(|id| id != caller && metaspace.extends(caller, id)))
    .then_some(current.super_class_id);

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
                method.class_id as usize,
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
            if metaspace.classes[method.class_id as usize]
                .init
                .initialized()
            {
                method
            } else {
                class_loader::init_class_id(index.class_id as usize, stack, heap, metaspace)?;
                metaspace.method_at(index)
            }
        } else {
            let receiver = actual.ok_or_else(null)?;
            if kind == Kind::Virtual {
                select_override(metaspace, receiver, method)
            } else if let Some(parent) = super_start {
                instance_methods(metaspace, parent, name, descriptor)
                    .next()
                    .unwrap_or(method)
            } else {
                method
            }
        }
    } else if is_static || name == "<init>" {
        return Err(missing().into());
    } else {
        let receiver = actual.ok_or_else(null)?;
        let lookup = if kind == Kind::Special {
            super_start
                .or_else(|| metaspace.loaded(current.loader, owner))
                .ok_or_else(missing)?
        } else {
            receiver
        };
        let implementation = instance_methods(metaspace, lookup, name, descriptor)
            .find(|m| kind == Kind::Special || !MethodAccessFlag::Private.is_set(m.access_flag));
        if let Some(method) = implementation {
            method
        } else {
            // 只有搜索默认方法时才可能加载新接口，需要先复制元空间里的名字。
            let name = name.clone();
            let descriptor = descriptor.clone();
            let index = select_default_method(lookup, &name, &descriptor, stack, heap, metaspace)?;
            metaspace.method_at(index)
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

    if !is_static {
        metaspace.constrain(caller, method.class_id as usize, &method.descriptor)?;
    }
    Ok(MethodIndex {
        class_id: method.class_id,
        method_id: method.method_id,
    })
}

fn call(
    kind: Kind,
    target: MethodIndex,
    receiver_class: Option<u32>,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    let method = metaspace.method_at(target);
    let frame = stack.last_mut().unwrap();
    frame.pc += if kind == Kind::Interface { 5 } else { 3 };
    // JDK 8 的 Object.<init>() 只有 return。此时才满足登记条件，接收者
    // 正好是 Finalizer.register(Object) 的参数。this()/super() 链只登记一次。
    if kind == Kind::Special && method.is_object_init() {
        if receiver_class.is_some_and(|id| metaspace.classes[id as usize].has_finalizer) {
            return crate::native::native_object::register_finalizer(stack, heap, metaspace);
        }
        // 只省略已解析的空 Object 构造器。跟踪、锁和栈溢出仍走普通调用。
        if method.code.as_slice() == [0xb1]
            && method.descriptor == "()V"
            && metaspace.classes[target.class_id as usize].loader == loader::Loader::Bootstrap
            && !MethodAccessFlag::Synchronized.is_set(method.access_flag)
            && stack.len() < crate::common::stack_frame::MAX_STACK_FRAMES
            && !log::log_enabled!(log::Level::Trace)
        {
            let frame = stack.last_mut().unwrap();
            frame.arguments(method)?;
            frame.op_stack.pop();
            std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
            return Ok(());
        }
    }
    if MethodAccessFlag::Native.is_set(method.access_flag) {
        let method = metaspace.native_method(target);
        return run_shared_native(method, stack, heap, metaspace);
    }
    if method.class_name == "java/lang/String"
        && metaspace.classes[target.class_id as usize].loader == loader::Loader::Bootstrap
        && stack.len() < crate::common::stack_frame::MAX_STACK_FRAMES
        && !MethodAccessFlag::Static.is_set(method.access_flag)
        && !MethodAccessFlag::Synchronized.is_set(method.access_flag)
        && !log::log_enabled!(log::Level::Trace)
    {
        let frame = stack.last_mut().unwrap();
        let class = &metaspace.classes[target.class_id as usize];
        if let Some(value) =
            super::string_intrinsics::evaluate(method, frame.arguments(method)?, class, heap)
        {
            frame
                .op_stack
                .truncate(frame.op_stack.len() - method.param.len() - 1);
            frame.op_stack.push(value);
            return Ok(());
        }
    }
    if metaspace
        .jit
        .as_ref()
        .is_some_and(|jit| jit.tiered || method.method_name != "<init>")
    {
        return crate::jit::invoke(target, stack, heap, metaspace);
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

pub(crate) fn parameter_layout(descriptor: &str) -> Option<ParameterLayout> {
    let mut rest = descriptor.strip_prefix('(')?;
    let mut parameters = Vec::new();
    let mut slots = 0;
    let mut has_reference_args = false;
    while !rest.starts_with(')') {
        let (ty, next) = next_type(rest)?;
        let start = descriptor.len() - rest.len();
        has_reference_args |= ty.starts_with(['L', '[']);
        parameters.push(start..start + ty.len());
        rest = next;
        slots += if matches!(ty, "J" | "D") { 2 } else { 1 };
    }
    let result = &rest[1..];
    if result != "V" && !next_type(result)?.1.is_empty() {
        return None;
    }
    Some(ParameterLayout {
        slots,
        parameters,
        last_call: None,
        previous_call: None,
        static_target: None,
        declared: None,
        interface_resolved: false,
        has_reference_args,
    })
}

pub fn get_parameter_count(descriptor: &str) -> usize {
    parameter_layout(descriptor).map_or(0, |layout| layout.parameters.len())
}
