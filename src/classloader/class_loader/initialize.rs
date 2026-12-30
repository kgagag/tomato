use super::*;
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

pub(super) fn run_clinit(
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
pub(super) fn init_constants(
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
pub(super) fn init_default_interfaces(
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
