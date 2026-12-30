mod registry;
use registry::invoke_native;
use std::sync::Arc;

use crate::{
    classfile::class::{MethodAccessFlag, MethodInfo},
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

use super::{
    native_access_controller::do_privileged,
    native_array::{get_length, new_array},
    native_class::{desired_assertion_status0, for_name, get_primitive_class},
    native_io,
    native_math::{
        self, double_to_raw_long_bits, float_to_raw_int_bits, int_bits_to_float,
        long_bits_to_double,
    },
    native_object::{clone_object, get_class, hash_code},
    native_reflect, native_socket,
    native_system::{self, array_copy},
    native_throwable,
};

pub fn run_native(
    method: &MethodInfo,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    if !MethodAccessFlag::Synchronized.is_set(method.access_flag) {
        return run_native_body(method, vm_stack, heap, metaspace);
    }
    run_shared_native(Arc::new(method.clone()), vm_stack, heap, metaspace)
}

pub(crate) fn run_shared_native(
    method: Arc<MethodInfo>,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    // Native 没有单独的 Java 栈帧。先保存参数和锁对象，在安全点竞争监视器。
    if MethodAccessFlag::Synchronized.is_set(method.access_flag) {
        let caller = vm_stack.last().ok_or_else(|| {
            JvmError::class_format(&method.class_name, "Missing native caller", None)
        })?;
        let args = caller.arguments(&method)?;
        let object = if MethodAccessFlag::Static.is_set(method.access_flag) {
            crate::utils::java::class_mirror(method.class_id as usize, vm_stack, heap, metaspace)?
        } else {
            match args.first() {
                Some(StackFrameValue::Reference(id)) => *id,
                _ => return Err(Exception::null_pointer("Null native receiver").into()),
            }
        };
        vm_stack.last_mut().unwrap().pause =
            Some(super::native_thread::Pause::SynchronizedNative { method, object });
        return Ok(());
    }
    run_native_body(&method, vm_stack, heap, metaspace)
}

pub(crate) fn run_native_body(
    method: &MethodInfo,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    // Native 没有独立栈帧，弹出参数后仍可能分配对象或阻塞。
    let frame = vm_stack
        .last()
        .ok_or_else(|| JvmError::class_format(&method.class_name, "Missing native caller", None))?;
    let args = frame.arguments(method)?;
    let base = heap.roots.temporary.len();
    for arg in args {
        if let StackFrameValue::Reference(id) = arg {
            heap.roots.temporary.push(*id);
        }
    }
    let result = invoke_native(method, vm_stack, heap, metaspace);
    if let Some(frame) = vm_stack.last_mut() {
        if frame.pause.is_some() {
            frame
                .native_roots
                .extend_from_slice(&heap.roots.temporary[base..]);
        }
    }
    heap.roots.temporary.truncate(base);
    result
}

// 这些 Native 不分配 Java 对象、不阻塞、不会回调 Java。解释器和 JIT 共用绑定。
pub(crate) enum LeafNative {
    CurrentThread,
    IdentityHash,
    IsInstance,
    IsAssignableFrom,
    ReadReference,
    ReadInt,
    ReadLong,
    AtomicWrite,
    ArrayCopy,
    BitCast(fn(&mut StackFrame) -> Result<(), Throwable>),
}

pub(crate) fn leaf_native(method: &MethodInfo) -> Option<LeafNative> {
    use LeafNative::*;
    Some(
        match (
            method.class_name.as_str(),
            method.method_name.as_str(),
            method.descriptor.as_str(),
        ) {
            ("java/lang/Thread", "currentThread", "()Ljava/lang/Thread;") => CurrentThread,
            ("java/lang/Class", "isInstance", "(Ljava/lang/Object;)Z") => IsInstance,
            ("java/lang/Class", "isAssignableFrom", "(Ljava/lang/Class;)Z") => IsAssignableFrom,
            ("java/lang/Object", "hashCode", "()I")
            | ("java/lang/System", "identityHashCode", "(Ljava/lang/Object;)I") => IdentityHash,
            (
                "sun/misc/Unsafe",
                "getObject" | "getObjectVolatile",
                "(Ljava/lang/Object;J)Ljava/lang/Object;",
            ) => ReadReference,
            ("sun/misc/Unsafe", "getIntVolatile", "(Ljava/lang/Object;J)I") => ReadInt,
            ("sun/misc/Unsafe", "getLongVolatile", "(Ljava/lang/Object;J)J") => ReadLong,
            ("sun/misc/Unsafe", "compareAndSwapInt", "(Ljava/lang/Object;JII)Z")
            | ("sun/misc/Unsafe", "compareAndSwapLong", "(Ljava/lang/Object;JJJ)Z")
            | (
                "sun/misc/Unsafe",
                "compareAndSwapObject",
                "(Ljava/lang/Object;JLjava/lang/Object;Ljava/lang/Object;)Z",
            )
            | (
                "sun/misc/Unsafe",
                "putInt" | "putIntVolatile" | "putOrderedInt",
                "(Ljava/lang/Object;JI)V",
            )
            | (
                "sun/misc/Unsafe",
                "putLong" | "putLongVolatile" | "putOrderedLong",
                "(Ljava/lang/Object;JJ)V",
            )
            | (
                "sun/misc/Unsafe",
                "putObject" | "putObjectVolatile" | "putOrderedObject",
                "(Ljava/lang/Object;JLjava/lang/Object;)V",
            ) => AtomicWrite,
            ("java/lang/System", "arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V") => {
                ArrayCopy
            }
            ("java/lang/Float", "floatToRawIntBits", "(F)I") => BitCast(float_to_raw_int_bits),
            ("java/lang/Double", "doubleToRawLongBits", "(D)J") => BitCast(double_to_raw_long_bits),
            ("java/lang/Double", "longBitsToDouble", "(J)D") => BitCast(long_bits_to_double),
            ("java/lang/Float", "intBitsToFloat", "(I)F") => BitCast(int_bits_to_float),
            _ => return None,
        },
    )
}
