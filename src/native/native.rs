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

fn invoke_native(
    method: &MethodInfo,
    vm_stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    if let Some(call) = leaf_native(method) {
        let frame = vm_stack.last_mut().unwrap();
        return match call {
            LeafNative::IsInstance | LeafNative::IsAssignableFrom => {
                super::native_class::test_type(frame, heap, metaspace, &method.method_name)
            }
            LeafNative::CurrentThread => {
                let id = if frame.thread_object == 0 {
                    metaspace.threads.main_id()
                } else {
                    frame.thread_object
                };
                frame.op_stack.push(StackFrameValue::Reference(id));
                Ok(())
            }
            LeafNative::IdentityHash => hash_code(frame, heap),
            LeafNative::ReadReference
            | LeafNative::ReadInt
            | LeafNative::ReadLong
            | LeafNative::AtomicWrite => {
                super::native_unsafe::atomic(frame, heap, metaspace, &method.method_name)
            }
            LeafNative::ArrayCopy => array_copy(frame, heap, metaspace),
            LeafNative::BitCast(convert) => convert(frame),
        };
    }
    // 构造方法标识符，用于匹配
    let key = (
        method.class_name.as_str(),
        method.method_name.as_str(),
        method.descriptor.as_str(),
    );

    match key {
        // Tomato 直接读取类元数据，无需预先缓存 JNI 字段 ID。
        ("java/io/ObjectStreamClass", "initNative", "()V") => Ok(()),
        ("java/io/ObjectOutputStream", "floatsToBytes", "([FI[BII)V")
        | ("java/io/ObjectOutputStream", "doublesToBytes", "([DI[BII)V")
        | ("java/io/ObjectInputStream", "bytesToFloats", "([BI[FII)V")
        | ("java/io/ObjectInputStream", "bytesToDoubles", "([BI[DII)V") => {
            native_io::object_stream_floats(vm_stack.last_mut().unwrap(), heap, key.1)
        }
        ("sun/management/MemoryImpl", "getMemoryManagers0", "()[Ljava/lang/management/MemoryManagerMXBean;")
        | ("sun/management/MemoryImpl", "getMemoryPools0", "()[Ljava/lang/management/MemoryPoolMXBean;") => {
            super::native_management::memory_beans(vm_stack, heap, metaspace, key.1)
        }
        ("sun/management/VMManagementImpl", "isThreadCpuTimeEnabled" | "isThreadAllocatedMemoryEnabled", "()Z") => {
            let frame = vm_stack.last_mut().unwrap();
            frame.pop_reference()?;
            frame.op_stack.push(StackFrameValue::Int(0));
            Ok(())
        }
        ("jdk/internal/platform/CgroupMetrics", "isUseContainerSupport", "()Z") => {
            // Tomato 不从 Linux cgroup 读取资源限制。
            vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Int(0));
            Ok(())
        }
        ("sun/management/OperatingSystemImpl", "initialize" | "initialize0", "()V")
        | ("sun/management/VMManagementImpl", "initOptionalSupportFields", "()V") => Ok(()),
        ("sun/management/VMManagementImpl", "getVersion0", "()Ljava/lang/String;")
        | ("sun/management/VMManagementImpl", "getProcessId", "()I")
        | ("sun/management/VMManagementImpl", "getStartupTime" | "getUptime0", "()J")
        | ("sun/management/VMManagementImpl", "getVmArguments0", "()[Ljava/lang/String;") => {
            native_system::runtime_info(vm_stack, heap, metaspace, key.1)
        }
        ("java/lang/System", "mapLibraryName", "(Ljava/lang/String;)Ljava/lang/String;")
        | ("java/lang/ClassLoader", "findBuiltinLib", "(Ljava/lang/String;)Ljava/lang/String;")
        | ("java/lang/ClassLoader$NativeLibrary", "load", "(Ljava/lang/String;Z)V") => {
            native_system::library(vm_stack, heap, metaspace, key.1)
        }
        ("java/net/InetAddress" | "java/net/Inet4Address" | "java/net/Inet6Address" | "java/net/NetworkInterface", "init", "()V") => Ok(()),
        ("java/net/NetworkInterface", "getAll", "()[Ljava/net/NetworkInterface;")
        | ("java/net/NetworkInterface", "getByName0", "(Ljava/lang/String;)Ljava/net/NetworkInterface;") => {
            native_socket::network_interfaces(vm_stack, heap, metaspace, key.1)
        }
        ("java/net/NetworkInterface", "getMacAddr0", "([BLjava/lang/String;I)[B") => {
            native_socket::hardware_address(vm_stack, heap, metaspace)
        }
        ("java/net/InetAddressImplFactory", "isIPv6Supported", "()Z") => {
            vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Int(1));
            Ok(())
        }
        ("java/net/SocketInputStream" | "java/net/SocketOutputStream", "init", "()V")
        | ("java/net/PlainSocketImpl" | "java/net/TwoStacksPlainSocketImpl", "initProto", "()V") => Ok(()),
        ("java/net/Inet6AddressImpl" | "java/net/Inet4AddressImpl", "lookupAllHostAddr" | "getHostByAddr" | "getLocalHostName", _)
        | ("java/net/PlainSocketImpl" | "java/net/TwoStacksPlainSocketImpl", "socketCreate" | "socketAvailable" | "socketConnect" | "socketAccept"
            | "socketBind" | "socketListen" | "socketShutdown" | "socketClose0" | "socketGetOption" | "socketSetOption0" | "socketNativeSetOption", _)
        | ("java/net/SocketInputStream", "socketRead0", "(Ljava/io/FileDescriptor;[BIII)I")
        | ("java/net/SocketOutputStream", "socketWrite0", "(Ljava/io/FileDescriptor;[BII)V") => {
            native_socket::socket(vm_stack, heap, metaspace, key.1, key.2)
        }
        ("sun/nio/fs/UnixNativeDispatcher", "init", "()I") => {
            vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Int(0));
            Ok(())
        }
        ("java/io/FileInputStream" | "java/io/FileOutputStream" | "java/io/FileDescriptor"
            | "java/io/UnixFileSystem" | "java/io/WinNTFileSystem", "initIDs", "()V") => Ok(()),
        ("java/io/UnixFileSystem" | "java/io/WinNTFileSystem", "canonicalize0", "(Ljava/lang/String;)Ljava/lang/String;")
        | ("java/io/WinNTFileSystem", "canonicalizeWithPrefix0", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;") => {
            native_io::canonicalize(vm_stack, heap, metaspace, key.1)
        }
        ("java/io/UnixFileSystem" | "java/io/WinNTFileSystem", "createFileExclusively", "(Ljava/lang/String;)Z") => {
            native_io::create_file_exclusively(vm_stack.last_mut().unwrap(), heap, metaspace)
        }
        ("java/io/UnixFileSystem" | "java/io/WinNTFileSystem", "rename0", "(Ljava/io/File;Ljava/io/File;)Z") => {
            native_io::rename(vm_stack.last_mut().unwrap(), heap, metaspace)
        }
        ("java/io/UnixFileSystem" | "java/io/WinNTFileSystem",
            "getBooleanAttributes0" | "getBooleanAttributes" | "getLength" | "getLastModifiedTime"
            | "setLastModifiedTime" | "delete0" | "createDirectory" | "checkAccess", _)
        | ("java/io/UnixFileSystem" | "java/io/WinNTFileSystem", "list", "(Ljava/io/File;)[Ljava/lang/String;") => {
            native_io::file_op(vm_stack, heap, metaspace, key.1)
        }
        ("sun/nio/fs/UnixNativeDispatcher", "opendir0", "(J)J")
        | ("sun/nio/fs/UnixNativeDispatcher", "readdir", "(J)[B")
        | ("sun/nio/fs/UnixNativeDispatcher", "closedir", "(J)V")
        | ("sun/nio/fs/UnixNativeDispatcher", "getcwd" | "open0" | "close" | "access0" | "mkdir0"
            | "rmdir0" | "unlink0" | "stat0" | "lstat0" | "fstat" | "utimes0" | "strerror" | "fchmod" | "fchown", _)
        | ("sun/nio/fs/UnixCopyFile", "transfer", "(IIJ)V") => {
            super::native_nio::unix(vm_stack, heap, metaspace, key.1)
        }
        #[cfg(unix)]
        ("sun/nio/ch/ServerSocketChannelImpl" | "sun/nio/ch/DatagramChannelImpl" | "sun/nio/ch/Net", "initIDs", "()V")
        | ("sun/nio/ch/EPollArrayWrapper" | "sun/net/ExtendedOptionsImpl", "init", "()V") => Ok(()),
        #[cfg(unix)]
        ("sun/net/ExtendedOptionsImpl", "flowSupported" | "keepAliveOptionsSupported", "()Z") => {
            vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Int(0));
            Ok(())
        }
        #[cfg(unix)]
        ("sun/nio/ch/Net", "socket0" | "bind0" | "listen" | "shutdown" | "isIPv6Available0"
            | "isExclusiveBindAvailable" | "localPort" | "localInetAddress" | "getIntOption0"
            | "setIntOption0" | "pollinValue" | "polloutValue" | "pollconnValue" | "pollerrValue"
            | "pollhupValue" | "pollnvalValue", _)
        | ("sun/nio/ch/Net", "connect0", "(ZLjava/io/FileDescriptor;Ljava/net/InetAddress;I)I")
        | ("sun/nio/ch/Net", "poll", "(Ljava/io/FileDescriptor;IJ)I")
        | ("sun/nio/ch/DatagramChannelImpl", "receive0", "(Ljava/io/FileDescriptor;JIZ)I")
        | ("sun/nio/ch/DatagramChannelImpl", "send0", "(ZLjava/io/FileDescriptor;JILjava/net/InetAddress;I)I")
        | ("sun/nio/ch/DatagramChannelImpl", "disconnect0", "(Ljava/io/FileDescriptor;Z)V")
        | ("sun/nio/ch/DatagramDispatcher", "read0" | "write0", "(Ljava/io/FileDescriptor;JI)I")
        | ("sun/nio/ch/NativeThread", "signal", "(J)V")
        | ("sun/nio/ch/SocketChannelImpl", "checkConnect", "(Ljava/io/FileDescriptor;ZZ)I")
        | ("sun/nio/ch/ServerSocketChannelImpl", "accept0", "(Ljava/io/FileDescriptor;Ljava/io/FileDescriptor;[Ljava/net/InetSocketAddress;)I")
        | ("sun/nio/ch/IOUtil", "fdVal" | "setfdVal" | "configureBlocking" | "makePipe" | "drain" | "fdLimit", _)
        | ("sun/nio/ch/FileDispatcherImpl", "preClose0" | "closeIntFD", _)
        | ("sun/nio/ch/EPollArrayWrapper", "epollCreate" | "epollCtl" | "epollWait" | "interrupt" | "sizeofEPollEvent" | "offsetofData", _) => {
            super::native_channel::invoke(vm_stack, heap, metaspace, key.1)
        }
        ("sun/nio/ch/FileDispatcherImpl", "readv0" | "writev0", "(Ljava/io/FileDescriptor;JI)J")
        | ("sun/nio/ch/FileDispatcherImpl", "read0" | "write0" | "pread0" | "pwrite0" | "seek0" | "size0" | "close0" | "truncate0" | "force0", _) => {
            super::native_nio::file(vm_stack.last_mut().unwrap(), heap, metaspace, key.1)
        }
        ("sun/nio/fs/LinuxNativeDispatcher", "flistxattr", "(IJI)I") => {
            let frame = vm_stack.last_mut().unwrap();
            frame.pop_int()?;
            frame.pop_long()?;
            frame.pop_int()?;
            frame.op_stack.push(StackFrameValue::Int(0));
            Ok(())
        }
        ("sun/nio/ch/NativeThread" | "sun/nio/ch/FileDispatcherImpl" | "sun/nio/fs/LinuxNativeDispatcher", "init", "()V")
        | ("sun/nio/ch/IOUtil", "initIDs", "()V") => Ok(()),
        ("sun/nio/ch/NativeThread", "current", "()J") => {
            let frame = vm_stack.last_mut().unwrap();
            frame.op_stack.push(StackFrameValue::Long(frame.thread_object.into()));
            Ok(())
        }
        ("sun/nio/ch/FileChannelImpl", "initIDs", "()J") => {
            vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Long(4096));
            Ok(())
        }
        ("sun/nio/ch/IOUtil", "iovMax", "()I") | ("sun/misc/Unsafe", "pageSize", "()I") => {
            let frame = vm_stack.last_mut().unwrap();
            if key.1 == "pageSize" {
                frame.pop_reference()?;
            }
            frame.op_stack.push(StackFrameValue::Int(if key.1 == "iovMax" { super::native_nio::IOV_MAX as i32 } else { 4096 }));
            Ok(())
        }
        ("sun/misc/Unsafe", "copyMemory", "(Ljava/lang/Object;JLjava/lang/Object;JJ)V")
        | ("sun/misc/Unsafe", "setMemory", "(Ljava/lang/Object;JJB)V") => {
            super::native_unsafe::copy_memory(vm_stack.last_mut().unwrap(), heap, key.1)
        }
        ("java/io/FileDescriptor", "sync", "()V") => {
            native_io::sync(vm_stack.last_mut().unwrap(), heap)
        }
        ("java/io/FileDescriptor", "set", "(I)J") => {
            // Windows 版 JDK 以 long handle 标记三个标准流。
            let frame = vm_stack.last_mut().unwrap();
            let stream = frame.pop_int()?;
            frame.op_stack.push(StackFrameValue::Long(stream.into()));
            Ok(())
        }
        ("java/io/FileInputStream", "open0", "(Ljava/lang/String;)V")
        | ("java/io/FileOutputStream", "open0", "(Ljava/lang/String;Z)V") => {
            native_io::open(
                vm_stack.last_mut().unwrap(),
                heap,
                metaspace,
                key.0 == "java/io/FileOutputStream",
            )
        }
        ("java/io/FileInputStream" | "java/io/FileOutputStream", "close0", "()V")
        | ("java/io/FileInputStream", "available" | "available0", "()I")
        | ("java/io/FileInputStream", "skip" | "skip0", "(J)J")
        | ("java/io/FileInputStream", "read0", "()I")
        | ("java/io/FileInputStream", "readBytes", "([BII)I")
        | ("java/io/FileOutputStream", "write", "(IZ)V")
        | ("java/io/FileOutputStream", "writeBytes", "([BIIZ)V") => {
            native_io::stream_op(vm_stack.last_mut().unwrap(), heap, metaspace, key.1)
        }
        // Tomato 的内建方法由此表静态注册，普通用户类的同名方法仍要走查找失败路径。
        (
            "java/lang/Object" | "java/lang/Class" | "java/lang/Thread"
            | "java/lang/ClassLoader" | "java/lang/invoke/MethodHandleNatives"
            | "sun/misc/Unsafe" | "sun/misc/Perf",
            "registerNatives",
            "()V",
        ) => Ok(()),
        ("java/lang/invoke/MethodHandleNatives", "getConstant", "(I)I") => {
            // Java 8 初始化时查询 COUNT_GWT。解释器不统计 guardWithTest 分支。
            let frame = vm_stack.last_mut().unwrap();
            if frame.pop_int()? != 4 {
                return Err(Exception::UnsupportedOperationException("Unknown method handle constant".into()).into());
            }
            frame.op_stack.push(StackFrameValue::Int(0));
            Ok(())
        }
        ("java/lang/invoke/MethodHandleNatives", "resolve",
         "(Ljava/lang/invoke/MemberName;Ljava/lang/Class;)Ljava/lang/invoke/MemberName;") => {
            super::native_access::resolve_handle(vm_stack, heap, metaspace)
        }
        ("sun/misc/VM", "latestUserDefinedLoader" | "latestUserDefinedLoader0", "()Ljava/lang/ClassLoader;") => {
            let loader = vm_stack.iter().rev().map(|frame| metaspace.classes[frame.class].loader.object(metaspace))
                .find(|value| matches!(value, StackFrameValue::Reference(_))).unwrap_or(StackFrameValue::Null);
            vm_stack.last_mut().unwrap().op_stack.push(loader);
            Ok(())
        }
        ("sun/misc/VM", "initialize", "()V") | ("java/lang/System", "registerNatives", "()V") => Ok(()),
        ("sun/misc/Signal", "findSignal", "(Ljava/lang/String;)I") => {
            // 不接管宿主进程的信号，Terminator 会跳过不支持的信号。
            let frame = vm_stack.last_mut().unwrap();
            frame.pop_reference()?;
            frame.op_stack.push(StackFrameValue::Int(-1));
            Ok(())
        }
        ("java/lang/Package", "getSystemPackage0", "(Ljava/lang/String;)Ljava/lang/String;") => {
            super::native_class::package_source(vm_stack, heap, metaspace)
        }
        ("sun/misc/Perf", "createLong", "(Ljava/lang/String;IIJ)Ljava/nio/ByteBuffer;") => {
            native_system::perf_counter(vm_stack, heap, metaspace)
        }
        ("sun/misc/URLClassPath", "getLookupCacheURLs", "(Ljava/lang/ClassLoader;)[Ljava/net/URL;") => {
            // 无共享类路径索引，JDK 回退到逐个搜索 URL。
            let frame = vm_stack.last_mut().unwrap();
            frame.pop_reference()?;
            frame.op_stack.push(StackFrameValue::Null);
            Ok(())
        }
        ("java/lang/ClassLoader", "findBootstrapClass" | "findLoadedClass0", "(Ljava/lang/String;)Ljava/lang/Class;") => {
            super::native_class::lookup(vm_stack, heap, metaspace, key.1 == "findLoadedClass0")
        }
        ("java/lang/ClassLoader", "resolveClass0", "(Ljava/lang/Class;)V") => {
            let frame = vm_stack.last_mut().unwrap();
            let mirror = native_io::pop_ref(frame)?;
            frame.pop_reference()?;
            if let Some(id) = metaspace.mirror_class(mirror,heap) {
                crate::classloader::loader::link_overrides(id,vm_stack,heap,metaspace)?;
            }
            Ok(())
        }
        ("java/util/concurrent/atomic/AtomicLong", "VMSupportsCS8", "()Z") => {
            // CAS 与普通读写使用相同宽度的原子单元。
            vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Int(1));
            Ok(())
        }
        ("sun/misc/Unsafe", "throwException", "(Ljava/lang/Throwable;)V") => {
            let frame = vm_stack.last_mut().unwrap();
            let cause = frame.pop_reference()?;
            frame.pop_reference()?;
            match cause {
                StackFrameValue::Reference(id) => Err(Throwable::JavaObject(id)),
                _ => Err(Exception::null_pointer("throwException").into()),
            }
        }
        ("sun/misc/Unsafe", "loadFence" | "storeFence" | "fullFence", "()V") => {
            use std::sync::atomic::{fence, Ordering};
            vm_stack.last_mut().unwrap().pop_reference()?;
            fence(match key.1 {
                "loadFence" => Ordering::Acquire,
                "storeFence" => Ordering::Release,
                _ => Ordering::SeqCst,
            });
            Ok(())
        }
        ("sun/misc/Unsafe", "getLoadAverage", "([DI)I") => {
            super::native_unsafe::load_average(vm_stack.last_mut().unwrap(), heap)
        }
        ("sun/misc/Unsafe", "allocateMemory", "(J)J")
        | ("sun/misc/Unsafe", "reallocateMemory", "(JJ)J")
        | ("sun/misc/Unsafe", "freeMemory", "(J)V")
        | ("sun/misc/Unsafe", "getByte", "(J)B")
        | ("sun/misc/Unsafe", "putByte", "(JB)V")
        | ("sun/misc/Unsafe", "getShort", "(J)S")
        | ("sun/misc/Unsafe", "putShort", "(JS)V")
        | ("sun/misc/Unsafe", "getChar", "(J)C")
        | ("sun/misc/Unsafe", "putChar", "(JC)V")
        | ("sun/misc/Unsafe", "getInt", "(J)I")
        | ("sun/misc/Unsafe", "putInt", "(JI)V")
        | ("sun/misc/Unsafe", "getLong" | "getAddress", "(J)J")
        | ("sun/misc/Unsafe", "putLong" | "putAddress", "(JJ)V")
        | ("sun/misc/Unsafe", "getFloat", "(J)F")
        | ("sun/misc/Unsafe", "putFloat", "(JF)V")
        | ("sun/misc/Unsafe", "getDouble", "(J)D")
        | ("sun/misc/Unsafe", "putDouble", "(JD)V") => {
            super::native_unsafe::memory(vm_stack.last_mut().unwrap(), heap, key.1)
        }
        ("sun/misc/Unsafe", "allocateInstance", "(Ljava/lang/Class;)Ljava/lang/Object;")
        | ("sun/misc/Unsafe", "shouldBeInitialized", "(Ljava/lang/Class;)Z")
        | ("sun/misc/Unsafe", "ensureClassInitialized", "(Ljava/lang/Class;)V") => {
            let frame = vm_stack.last_mut().unwrap();
            let mirror = native_io::pop_ref(frame)?;
            frame.pop_reference()?;
            let name = super::native_access::class_name(mirror, heap, metaspace)?;
            let allocate = key.1 == "allocateInstance";
            let simple = name.starts_with('[') || crate::interpreter::instructions::opcode_instanceof::primitive(&name);
            if key.1 == "shouldBeInitialized" {
                let needed = if simple { false } else { let id = super::native_access::resolve_mirror(mirror, vm_stack, heap, metaspace)?; !metaspace.classes[id].init.initialized() };
                vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Int(needed as i32));
                return Ok(());
            }
            if simple {
                if allocate {
                    return Err(Exception::InstantiationException(name).into());
                }
                return Ok(());
            }
            let class_id = super::native_access::resolve_mirror(mirror, vm_stack, heap, metaspace)?;
            crate::classloader::class_loader::init_class_id(class_id, vm_stack, heap, metaspace)?;
            let class = &metaspace.classes[class_id];
            if allocate {
                // Unsafe 只分配对象，不调用实例构造器。
                if class.is_interface() || MethodAccessFlag::Abstract.is_set(class.access_flags) {
                    return Err(Exception::InstantiationException(name).into());
                }
                let class_id = class.id;
                let id = heap.alloc(vm_stack, metaspace).object(class_id)?;
                vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(id as u32));
            }
            Ok(())
        }
        ("sun/misc/Unsafe", "staticFieldBase", "(Ljava/lang/reflect/Field;)Ljava/lang/Object;") => {
            let frame = vm_stack.last_mut().unwrap();
            let field = native_io::pop_ref(frame)?;
            frame.pop_reference()?;
            let (owner, _) = super::native_unsafe::field_layout(field, heap, metaspace, true)?;
            let id = crate::utils::java::class_mirror(owner, vm_stack, heap, metaspace)?;
            vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(id));
            Ok(())
        }
        ("sun/misc/Unsafe", "putFloat" | "putFloatVolatile", "(Ljava/lang/Object;JF)V")
        | ("sun/misc/Unsafe", "getFloat" | "getFloatVolatile", "(Ljava/lang/Object;J)F")
        | ("sun/misc/Unsafe", "putDouble" | "putDoubleVolatile", "(Ljava/lang/Object;JD)V")
        | ("sun/misc/Unsafe", "getDouble" | "getDoubleVolatile", "(Ljava/lang/Object;J)D")
        | ("sun/misc/Unsafe", "putChar" | "putCharVolatile", "(Ljava/lang/Object;JC)V")
        | ("sun/misc/Unsafe", "getChar" | "getCharVolatile", "(Ljava/lang/Object;J)C")
        | ("sun/misc/Unsafe", "putShort" | "putShortVolatile", "(Ljava/lang/Object;JS)V")
        | ("sun/misc/Unsafe", "getShort" | "getShortVolatile", "(Ljava/lang/Object;J)S")
        | ("sun/misc/Unsafe", "putByte" | "putByteVolatile", "(Ljava/lang/Object;JB)V")
        | ("sun/misc/Unsafe", "getByte" | "getByteVolatile", "(Ljava/lang/Object;J)B")
        | ("sun/misc/Unsafe", "putBoolean" | "putBooleanVolatile", "(Ljava/lang/Object;JZ)V")
        | ("sun/misc/Unsafe", "getBoolean" | "getBooleanVolatile", "(Ljava/lang/Object;J)Z")
        | ("sun/misc/Unsafe", "getInt" | "getIntVolatile", "(Ljava/lang/Object;J)I")
        | ("sun/misc/Unsafe", "getLong" | "getLongVolatile", "(Ljava/lang/Object;J)J") => {
            super::native_unsafe::atomic(vm_stack.last_mut().unwrap(), heap, metaspace, key.1)
        }
        ("sun/misc/Unsafe", "arrayBaseOffset" | "arrayIndexScale", "(Ljava/lang/Class;)I")
        | ("sun/misc/Unsafe", "addressSize", "()I")
        | ("sun/misc/Unsafe", "objectFieldOffset" | "staticFieldOffset", "(Ljava/lang/reflect/Field;)J") => {
            super::native_unsafe::layout(vm_stack.last_mut().unwrap(), heap, metaspace, key.1)
        }
        ("java/lang/Thread", "dumpThreads", "([Ljava/lang/Thread;)[[Ljava/lang/StackTraceElement;") => {
            super::native_throwable::dump_threads(vm_stack, heap, metaspace)
        }
        ("java/lang/Thread", "getThreads", "()[Ljava/lang/Thread;") => {
            let ids = metaspace.threads.live_ids();
            heap.roots.temporary.extend_from_slice(&ids);
            let class = metaspace.class_id("java/lang/Thread") as u32;
            let array = heap.alloc(vm_stack, metaspace).reference_array(class, ids.len() as u32, 1, 12)? as u32;
            for (i, id) in ids.into_iter().enumerate() {
                heap.put_reference_array_element(array, i, id.into());
            }
            vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Reference(array));
            Ok(())
        }
        ("java/lang/System", "setIn0", "(Ljava/io/InputStream;)V")
        | ("java/lang/System", "setOut0" | "setErr0", "(Ljava/io/PrintStream;)V") => {
            let field = match key.1 {
                "setIn0" => "in",
                "setOut0" => "out",
                _ => "err",
            };
            let stream = vm_stack.last_mut().unwrap().pop_reference()?;
            metaspace.put_field_value_to_root(&method.class_name, &field.into(), stream)
        }
        ("java/lang/System", "initProperties", "(Ljava/util/Properties;)Ljava/util/Properties;") => {
            native_system::init_properties(vm_stack, heap, metaspace)
        }
        ("java/util/zip/ZipFile", "initIDs", "()V")
        | ("java/util/zip/ZipFile", "open", "(Ljava/lang/String;IJZ)J")
        | ("java/util/zip/ZipFile", "close", "(J)V")
        | ("java/util/zip/ZipFile", "freeEntry", "(JJ)V")
        | ("java/util/zip/ZipFile", "getTotal" | "getManifestNum" | "getEntryMethod" | "getEntryFlag", "(J)I")
        | ("java/util/zip/ZipFile", "startsWithLOC", "(J)Z")
        | ("java/util/zip/ZipFile", "getNextEntry", "(JI)J")
        | ("java/util/zip/ZipFile", "getEntry", "(J[BZ)J" | "(J[B)J")
        | ("java/util/zip/ZipFile", "getEntryTime" | "getEntryCrc" | "getEntryCSize" | "getEntrySize", "(J)J")
        | ("java/util/zip/ZipFile", "getEntryBytes", "(JI)[B")
        | ("java/util/zip/ZipFile", "getCommentBytes", "(J)[B")
        | ("java/util/zip/ZipFile", "read", "(JJJ[BII)I")
        | ("java/util/jar/JarFile", "getMetaInfEntryNames", "()[Ljava/lang/String;") => {
            super::native_zipfile::run(vm_stack, heap, metaspace, key.1, key.2)
        }
        ("java/util/zip/Deflater" | "java/util/zip/Inflater", "initIDs", "()V") => Ok(()),
        ("java/util/zip/Deflater", "init", "(IIZ)J")
        | ("java/util/zip/Inflater", "init", "(Z)J")
        | ("java/util/zip/Deflater" | "java/util/zip/Inflater", "reset" | "end", "(J)V")
        | ("java/util/zip/Deflater", "deflateBytes", "(J[BIII)I")
        | ("java/util/zip/Inflater", "inflateBytes", "(J[BII)I") => {
            super::native_zip::run(vm_stack.last_mut().unwrap(), heap, metaspace, key.0, key.1)
        }
        ("java/util/zip/CRC32", "update", "(II)I")
        | ("java/util/zip/CRC32", "updateBytes", "(I[BII)I") => {
            native_io::crc32(vm_stack.last_mut().unwrap(), heap, key.1)
        }
        ("java/util/TimeZone", "getSystemTimeZoneID", "(Ljava/lang/String;)Ljava/lang/String;") => {
            native_system::time_zone_id(vm_stack, heap, metaspace)
        }
        ("java/lang/ProcessEnvironment", "environ", "()[[B") => {
            native_system::environ(vm_stack, heap, metaspace)
        }
        ("java/lang/ProcessEnvironment", "environmentBlock", "()Ljava/lang/String;") => {
            native_system::environment_block(vm_stack, heap, metaspace)
        }
        ("sun/misc/Unsafe", "defineClass", "(Ljava/lang/String;[BIILjava/lang/ClassLoader;Ljava/security/ProtectionDomain;)Ljava/lang/Class;")
        | ("java/lang/reflect/Proxy", "defineClass0", "(Ljava/lang/ClassLoader;Ljava/lang/String;[BII)Ljava/lang/Class;")
        | ("java/lang/ClassLoader", "defineClass0", "(Ljava/lang/String;[BIILjava/security/ProtectionDomain;)Ljava/lang/Class;")
        | ("java/lang/ClassLoader", "defineClass1", "(Ljava/lang/String;[BIILjava/security/ProtectionDomain;Ljava/lang/String;)Ljava/lang/Class;")
        | ("java/lang/ClassLoader", "defineClass2", "(Ljava/lang/String;Ljava/nio/ByteBuffer;IILjava/security/ProtectionDomain;Ljava/lang/String;)Ljava/lang/Class;") => {
            super::native_reflect::define_class(vm_stack, heap, metaspace, key.0, key.1)
        }
        ("sun/reflect/ConstantPool", "getUTF8At0", "(Ljava/lang/Object;I)Ljava/lang/String;")
        | ("sun/reflect/ConstantPool", "getIntAt0", "(Ljava/lang/Object;I)I")
        | ("sun/reflect/ConstantPool", "getLongAt0", "(Ljava/lang/Object;I)J")
        | ("sun/reflect/ConstantPool", "getFloatAt0", "(Ljava/lang/Object;I)F")
        | ("sun/reflect/ConstantPool", "getDoubleAt0", "(Ljava/lang/Object;I)D") => {
            super::native_reflect::constant(vm_stack, heap, metaspace, key.1)
        }
        ("java/lang/Runtime", "gc", "()V") => {
            vm_stack.last_mut().unwrap().pop_reference()?;
            heap.collect_stack(vm_stack, metaspace)
        }
        ("java/lang/Runtime", "runFinalization0", "()V") => {
            super::native_object::call_finalizer(vm_stack, heap, metaspace, "runFinalization", "()V")
        }
        ("java/lang/Runtime", method @ ("maxMemory" | "totalMemory" | "freeMemory"), "()J") => {
            let frame = vm_stack.last_mut().unwrap();
            frame.pop_reference()?;
            let bytes = if method == "freeMemory" { heap.free_bytes() } else { heap.capacity() };
            frame.op_stack.push(StackFrameValue::Long(bytes as i64));
            Ok(())
        }
        ("java/lang/Runtime", "availableProcessors", "()I") => {
            let frame = vm_stack.last_mut().unwrap();
            frame.pop_reference()?;
            let count = std::thread::available_parallelism().map_or(1, |n| n.get());
            frame.op_stack.push(StackFrameValue::Int(count as i32));
            Ok(())
        }
        ("java/security/AccessController", "getStackAccessControlContext" | "getInheritedAccessControlContext", "()Ljava/security/AccessControlContext;") => {
            vm_stack.last_mut().unwrap().op_stack.push(StackFrameValue::Null);
            Ok(())
        }
        ("java/security/AccessController", "doPrivileged", desc) => {
            if desc.contains("Ljava/security/AccessControlContext;") {
                vm_stack.last_mut().unwrap().pop_reference()?;
            }
            if desc.starts_with("(Ljava/security/PrivilegedExceptionAction;") {
                vm_stack.last_mut().unwrap().callback = Some(super::native_access::Callback::Privileged);
            }
            do_privileged(vm_stack, heap, metaspace)
        }
        ("java/lang/System", "currentTimeMillis", "()J") => {
            native_system::current_time_millis(vm_stack, heap, metaspace);
            Ok(())
        }
        ("java/lang/System", "nanoTime", "()J") => {
            native_system::nano_time(vm_stack.last_mut().unwrap());
            Ok(())
        }
        ("sun/reflect/NativeMethodAccessorImpl", "invoke0", "(Ljava/lang/reflect/Method;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;")
        | ("sun/reflect/NativeConstructorAccessorImpl", "newInstance0", "(Ljava/lang/reflect/Constructor;[Ljava/lang/Object;)Ljava/lang/Object;") => {
            super::native_access::call(vm_stack, heap, metaspace, key.1 == "newInstance0")
        }
        ("java/lang/reflect/Executable", "getParameters0", "()[Ljava/lang/reflect/Parameter;") => {
            native_reflect::parameters(vm_stack, heap, metaspace)
        }
        ("java/lang/reflect/Field" | "java/lang/reflect/Executable", "getTypeAnnotationBytes0", "()[B") => {
            native_reflect::type_annotations(vm_stack, heap, metaspace, key.0 == "java/lang/reflect/Field")
        }
        ("sun/reflect/Reflection", "getCallerClass", "()Ljava/lang/Class;") => {
            native_reflect::caller_class(vm_stack, heap, metaspace)
        }
        ("java/io/ObjectStreamClass", "hasStaticInitializer", "(Ljava/lang/Class;)Z")
        | ("sun/reflect/Reflection", "getClassAccessFlags", "(Ljava/lang/Class;)I")
        | ("java/lang/Class", "getEnclosingMethod0", "()[Ljava/lang/Object;")
        | ("java/lang/Class", "getProtectionDomain0", "()Ljava/security/ProtectionDomain;")
        | ("java/lang/Class", "getDeclaredClasses0", "()[Ljava/lang/Class;")
        | ("java/lang/Class", "getDeclaringClass0", "()Ljava/lang/Class;")
        | ("java/lang/Class", "getGenericSignature0", "()Ljava/lang/String;")
        | ("java/lang/Class", "getConstantPool", "()Lsun/reflect/ConstantPool;")
        | ("java/lang/Class", "getRawAnnotations" | "getRawTypeAnnotations", "()[B")
        | ("java/lang/Class", "getModifiers", "()I")
        | ("java/lang/Class", "isInterface" | "isArray" | "isPrimitive", "()Z")
        | ("java/lang/Class", "getComponentType", "()Ljava/lang/Class;")
        | ("java/lang/Class", "getSuperclass", "()Ljava/lang/Class;")
        | ("java/lang/Class", "getInterfaces0", "()[Ljava/lang/Class;")
        | ("java/lang/Class", "getDeclaredMethods0", "(Z)[Ljava/lang/reflect/Method;")
        | ("java/lang/Class", "getDeclaredConstructors0", "(Z)[Ljava/lang/reflect/Constructor;")
        | ("java/lang/Class", "getDeclaredFields0", "(Z)[Ljava/lang/reflect/Field;") => {
            native_reflect::query(vm_stack, heap, metaspace, key.1)
        }
        ("java/lang/Class", "desiredAssertionStatus0", "(Ljava/lang/Class;)Z") => {
            desired_assertion_status0(vm_stack.last_mut().unwrap())
        }
        ("java/lang/Class", "forName0", "(Ljava/lang/String;ZLjava/lang/ClassLoader;Ljava/lang/Class;)Ljava/lang/Class;") => {
            let frame = vm_stack.last_mut().unwrap();
            frame.pop_reference()?; // caller
            let loader = crate::classloader::loader::Loader::from_object(frame.pop_reference()?, metaspace);
            let initialize = frame.pop_int()? != 0;
            for_name(vm_stack, heap, metaspace, initialize, loader)
        }
        ("java/lang/Class", "getPrimitiveClass", "(Ljava/lang/String;)Ljava/lang/Class;") => {
            get_primitive_class(vm_stack, heap, metaspace)
        }
        ("java/lang/StrictMath", "sin", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::sin)
        }
        ("java/lang/StrictMath", "cos", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::cos)
        }
        ("java/lang/StrictMath", "tan", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::tan)
        }
        ("java/lang/StrictMath", "asin", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::asin)
        }
        ("java/lang/StrictMath", "acos", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::acos)
        }
        ("java/lang/StrictMath", "atan", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::atan)
        }
        ("java/lang/StrictMath", "exp", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::exp)
        }
        ("java/lang/StrictMath", "log", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::ln)
        }
        ("java/lang/StrictMath", "log10", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::log10)
        }
        ("java/lang/StrictMath", "sqrt", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::sqrt)
        }
        ("java/lang/StrictMath", "cbrt", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::cbrt)
        }
        ("java/lang/StrictMath", "sinh", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::sinh)
        }
        ("java/lang/StrictMath", "cosh", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::cosh)
        }
        ("java/lang/StrictMath", "tanh", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::tanh)
        }
        ("java/lang/StrictMath", "expm1", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::exp_m1)
        }
        ("java/lang/StrictMath", "log1p", "(D)D") => {
            native_math::unary(vm_stack.last_mut().unwrap(), f64::ln_1p)
        }
        ("java/lang/StrictMath", "atan2", "(DD)D") => {
            native_math::binary(vm_stack.last_mut().unwrap(), f64::atan2)
        }
        ("java/lang/StrictMath", "pow", "(DD)D") => {
            native_math::binary(vm_stack.last_mut().unwrap(), native_math::pow)
        }
        ("java/lang/StrictMath", "hypot", "(DD)D") => {
            native_math::binary(vm_stack.last_mut().unwrap(), f64::hypot)
        }
        ("java/lang/StrictMath", "IEEEremainder", "(DD)D") => {
            native_math::binary(vm_stack.last_mut().unwrap(), native_math::ieee_remainder)
        }
        ("sun/misc/Unsafe", "park", "(ZJ)V")
        | ("sun/misc/Unsafe", "unpark", "(Ljava/lang/Object;)V")
        | ("sun/misc/Unsafe", "monitorEnter" | "monitorExit", "(Ljava/lang/Object;)V")
        | ("sun/misc/Unsafe", "tryMonitorEnter", "(Ljava/lang/Object;)Z")
        | ("java/lang/Thread", "start0", "()V")
        | ("java/lang/Thread", "isAlive", "()Z")
        | ("java/lang/Thread", "setPriority0", "(I)V")
        | ("java/lang/Thread", "setNativeName", "(Ljava/lang/String;)V")
        | ("java/lang/Thread", "yield" | "interrupt0", "()V")
        | ("java/lang/Thread", "isInterrupted", "(Z)Z")
        | ("java/lang/Thread", "holdsLock", "(Ljava/lang/Object;)Z")
        | ("java/lang/Thread", "sleep", "(J)V")
        | ("java/lang/Object", "wait", "(J)V")
        | ("java/lang/Object", "notify" | "notifyAll", "()V") => {
            super::native_thread::invoke(key.1, vm_stack.last_mut().unwrap(), heap, metaspace)
        }
        ("java/lang/Object", "clone", "()Ljava/lang/Object;") => {
            clone_object(vm_stack, heap, metaspace)
        }
        ("java/lang/Object", "getClass", "()Ljava/lang/Class;") => {
            get_class(vm_stack, heap, metaspace)
        }
        ("java/lang/reflect/Array", "getLength", "(Ljava/lang/Object;)I") => {
            get_length(vm_stack.last_mut().unwrap(), heap)
        }
        ("java/lang/reflect/Array", "newArray", "(Ljava/lang/Class;I)Ljava/lang/Object;")
        | ("java/lang/reflect/Array", "multiNewArray", "(Ljava/lang/Class;[I)Ljava/lang/Object;") => {
            new_array(vm_stack, heap, metaspace)
        }
        ("java/lang/reflect/Array", op, desc) if op.starts_with("get") || op.starts_with("set") => {
            super::native_array::access(vm_stack, heap, metaspace, op.starts_with("set"), desc)
        }
        ("java/lang/String", "intern", "()Ljava/lang/String;") => {
            let frame = vm_stack.last_mut().unwrap();
            let StackFrameValue::Reference(id) = frame.pop_reference()? else {
                return Err(Exception::null_pointer("String.intern").into());
            };
            let units = crate::utils::java::string_units(id, heap, metaspace)?;
            let canonical = heap.intern_string(units, id);
            frame.op_stack.push(StackFrameValue::Reference(canonical));
            Ok(())
        }

        ("java/lang/Throwable", "getStackTraceDepth", "()I")
        | ("java/lang/Throwable", "getStackTraceElement", "(I)Ljava/lang/StackTraceElement;") => {
            native_throwable::trace(vm_stack, heap, metaspace, key.1)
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
