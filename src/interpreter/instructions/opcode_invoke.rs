mod descriptor;
mod resolve;

pub use descriptor::get_parameter_count;
pub(crate) use descriptor::parameter_layout;
use resolve::{method_ref, resolve_target};
pub(crate) use resolve::{resolve_interface_method, select_default_method, select_override};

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
