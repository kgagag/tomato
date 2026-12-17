use crate::{
    classfile::class::MethodInfo,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    native::native_stringcoding,
    runtime::{heap::Heap, metaspace::Metaspace},
};

use super::{
    native_access_controller::do_privileged,
    native_array::new_array,
    native_class::{desired_assertion_status0, for_name, get_primitive_class},
    native_math::{
        double_to_raw_long_bits, float_to_raw_int_bits, int_bits_to_float, long_bits_to_double,
    },
    native_object::{get_class, hash_code},
    native_system::{self, array_copy},
    native_throwable,
};

pub fn run_native(
    method: &MethodInfo,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    // 构造方法标识符，用于匹配
    let key = (
        method.class_name.as_str(),
        method.method_name.as_str(),
        method.descriptor.as_str(),
    );

    match key {
        // Tomato 的内建方法由此表静态注册，普通用户类的同名方法仍要走查找失败路径。
        (
            "java/lang/Object" | "java/lang/System" | "java/lang/Class" | "java/lang/Thread",
            "registerNatives",
            "()V",
        ) => Ok(()),
        (
            "java/security/AccessController",
            "doPrivileged",
            "(Ljava/security/PrivilegedAction;)Ljava/lang/Object;",
        ) => do_privileged(vm_stack, heap, metaspace),
        ("java/lang/System", "arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V") => {
            array_copy(vm_stack.last_mut().unwrap(), heap)
        }
        ("java/lang/System", "currentTimeMillis", "()J") => {
            native_system::current_time_millis(vm_stack, heap, metaspace);
            Ok(())
        }
        ("java/lang/System", "nanoTime", "()J") => {
            native_system::nano_time(vm_stack, heap, metaspace);
            Ok(())
        }
        ("java/lang/Class", "desiredAssertionStatus0", "(Ljava/lang/Class;)Z") => {
            let frame_index = vm_stack.len() - 1;
            desired_assertion_status0(&mut vm_stack[frame_index]);
            Ok(())
        }
        ("java/lang/Class", "forName", "(Ljava/lang/String;)Ljava/lang/Class;") => {
            for_name(vm_stack, heap, metaspace)
        }
        ("java/lang/Class", "getPrimitiveClass", "(Ljava/lang/String;)Ljava/lang/Class;") => {
            get_primitive_class(vm_stack, heap, metaspace)
        }
        ("java/lang/Float", "floatToRawIntBits", "(F)I") => {
            let frame_index = vm_stack.len() - 1;
            float_to_raw_int_bits(&mut vm_stack[frame_index]);
            Ok(())
        }
        ("java/lang/Double", "doubleToRawLongBits", "(D)J") => {
            let frame_index = vm_stack.len() - 1;
            double_to_raw_long_bits(&mut vm_stack[frame_index]);
            Ok(())
        }
        ("java/lang/Double", "longBitsToDouble", "(J)D") => {
            let frame_index = vm_stack.len() - 1;
            long_bits_to_double(&mut vm_stack[frame_index]);
            Ok(())
        }
        ("java/lang/Float", "intBitsToFloat", "(I)F") => {
            let frame_index = vm_stack.len() - 1;
            int_bits_to_float(&mut vm_stack[frame_index]);
            Ok(())
        }
        ("java/lang/Object", "hashCode", "()I") => {
            let frame_index = vm_stack.len() - 1;
            hash_code(&mut vm_stack[frame_index]);
            Ok(())
        }
        ("java/lang/Object", "getClass", "()Ljava/lang/Class;") => {
            get_class(vm_stack, heap, metaspace)
        }
        ("java/lang/reflect/Array", "newArray", "(Ljava/lang/Class;I)Ljava/lang/Object;") => {
            new_array(vm_stack, heap, metaspace)
        }
        ("java/lang/String", "intern", "()Ljava/lang/String;") => {
            let frame = vm_stack.last_mut().unwrap();
            let Some(StackFrameValue::Reference(id)) = frame.op_stack.pop() else {
                return Err(Exception::null_pointer("String.intern").into());
            };
            let units = crate::utils::java::string_units(id, heap, metaspace)?;
            let canonical = heap.intern_string(units, id);
            frame.op_stack.push(StackFrameValue::Reference(canonical));
            Ok(())
        }
        ("java/lang/StringCoding", "encode0", "([CII)[B") => {
            native_stringcoding::encode0(vm_stack, heap, metaspace)
        }
        ("java/lang/StringCoding", "decode0", "([BII)[C") => {
            native_stringcoding::decode0(vm_stack, heap, metaspace)
        }
        ("java/lang/Throwable", "fillInStackTrace", "(I)Ljava/lang/Throwable;") => {
            native_throwable::fill_in_stack_trace(vm_stack, heap, metaspace)
        }
        _ => Err(JvmError::UnsatisfiedLinkError {
            library_name: method.class_name.clone(),
            function_name: Some(format!("{}{}", method.method_name, method.descriptor)),
            os_error: None,
            message: "Native method not found".into(),
        }
        .into()),
    }
}
