use std::sync::Arc;

use crate::{
    classfile::class::MethodAccessFlag,
    classloader::class_loader::{find_class, init_class, init_class_id},
    common::{
        error::{JvmError, Throwable},
        stack_frame::{create_stack_frame, StackFrame},
        value::StackFrameValue::{self, Reference},
    },
    interpreter::instructions::op_code::do_opcode,
    runtime::{heap::Heap, metaspace::Metaspace},
};

// 每个线程持有自己的执行上下文。共享对象和类定义由 Runtime 持有。
pub struct Vm {
    pub heap: Heap,
    pub metaspace: Metaspace,
}

pub struct Runtime {
    heap: Arc<super::heap::SharedHeap>,
    metadata: Arc<super::metaspace::SharedMetadata>,
    classes: super::classes::Classes,
    world: Arc<crate::memory::gc::World>,
    trace_gc: bool,
    options: Vec<String>,
    start_time: std::time::SystemTime,
    uptime: std::time::Instant,
}
pub type SharedRuntime = Arc<Runtime>;

impl Runtime {
    fn attach(&self) -> Vm {
        let mut metaspace = Metaspace {
            shared: self.metadata.clone(),
            classes: self.classes.share(),
            threads: self.world.threads.clone(),
            start_time: self.start_time,
            uptime: self.uptime,
            ..Metaspace::create()
        };
        metaspace
            .configure_jit(&self.options)
            .expect("validated JIT options");
        Vm {
            heap: Heap::attach(self.heap.clone(), self.world.clone(), self.trace_gc),
            metaspace,
        }
    }
}

impl Vm {
    pub fn create() -> Vm {
        Self::with_limit(super::heap::DEFAULT_HEAP_SIZE)
    }

    pub fn with_limit(limit: usize) -> Self {
        let heap = Heap::with_limit(limit);
        let mut metaspace = Metaspace::create();
        metaspace.threads = heap.roots.world.threads.clone();
        Self { heap, metaspace }
    }

    // Thread 构造器会查询当前线程。先注册主线程，再调用 JDK 的构造器。
    pub fn bootstrap(&mut self) -> Result<u32, Throwable> {
        let Self {
            heap,
            metaspace: space,
        } = self;
        let stack = &mut Vec::new();
        let thread = init_class(&"java/lang/Thread".into(), stack, heap, space)?.id;
        let main = heap.alloc(stack, space).object(thread)? as u32;
        space.threads.register_main(main);
        let base = heap.roots.enter();
        let group = init_class(&"java/lang/ThreadGroup".into(), stack, heap, space)?.id;
        let system = heap.alloc(stack, space).object(group)? as u32;
        let group = heap.alloc(stack, space).object(group)? as u32;
        let name = crate::utils::java::create_string_object("main".into(), stack, heap, space)?;
        let fields = &space.classes[thread].field_info;
        heap.put_field_i32(main, fields["priority"].offset, 5);
        heap.put_field_i32(main, fields["threadStatus"].offset, 0x0005);

        self.boot_call("java/lang/ThreadGroup", "<init>", "()V", &[system])?;
        let ctor = "(Ljava/lang/ThreadGroup;Ljava/lang/String;)V";
        self.boot_call(
            "java/lang/ThreadGroup",
            "<init>",
            ctor,
            &[group, system, name],
        )?;
        self.boot_call("java/lang/Thread", "<init>", ctor, &[main, group, name])?;
        self.heap.roots.leave(base);
        self.boot_call("java/lang/System", "initializeSystemClass", "()V", &[])?;
        self.boot_call("java/lang/ClassLoader", "initSystemClassLoader", "()V", &[])?;
        crate::exception::reserve_oom(&mut self.heap, &mut self.metaspace)?;
        Ok(main)
    }

    fn boot_call(
        &mut self,
        owner: &str,
        name: &str,
        desc: &str,
        args: &[u32],
    ) -> Result<(), Throwable> {
        init_class(
            &owner.into(),
            &mut vec![],
            &mut self.heap,
            &mut self.metaspace,
        )?;
        let mut entry = self
            .metaspace
            .get_method_from_pool(owner, name, desc)
            .and_then(create_stack_frame)
            .ok_or_else(|| JvmError::no_such_method(owner, name, desc))?;
        entry.thread_object = self.metaspace.threads.main_id();
        for (slot, &id) in args.iter().enumerate() {
            entry.store_local(slot, Reference(id))?;
        }
        crate::interpreter::instructions::op_code::do_opcode(
            &mut vec![entry],
            &mut self.heap,
            &mut self.metaspace,
        )
    }

    pub fn into_shared(self) -> SharedRuntime {
        let threads = Arc::clone(&self.metaspace.threads);
        let runtime = Arc::new(Runtime {
            heap: self.heap.shared.clone(),
            world: self.heap.roots.world.clone(),
            trace_gc: self.heap.trace_gc,
            metadata: self.metaspace.shared,
            classes: self.metaspace.classes.share(),
            options: self.metaspace.vm_options,
            start_time: self.metaspace.start_time,
            uptime: self.metaspace.uptime,
        });
        threads.attach(&runtime);
        runtime
    }
}

pub struct JavaThread {
    pub runtime: SharedRuntime,
    stack: Vec<StackFrame>,
    object_id: u32,
    vm: Vm,
}

impl JavaThread {
    pub fn new(runtime: SharedRuntime, object_id: u32) -> Self {
        let vm = runtime.attach();
        Self {
            runtime,
            vm,
            stack: Vec::new(),
            object_id,
        }
    }

    pub fn metaspace(&self) -> &Metaspace {
        &self.vm.metaspace
    }

    // 外部检查堆时也要进入安全点协议，不能让 GC 同时移动对象。
    pub fn inspect_heap<T>(&mut self, read: impl FnOnce(&Heap) -> T) -> T {
        self.vm.heap.roots.start();
        let result = read(&self.vm.heap);
        self.vm.heap.roots.finish();
        result
    }

    pub fn prepare_main(
        &mut self,
        main_class_path: String,
        args: Vec<String>,
    ) -> Result<(u32, StackFrame), Throwable> {
        self.vm.heap.roots.start();
        let result = self.main_entry(main_class_path, args);
        if let Err(Throwable::JavaObject(id)) = &result {
            self.report_startup_exception(*id);
        }
        self.vm.heap.roots.finish();
        if result.is_err() {
            // <clinit> 可能已经启动了等待 main.join() 的工作线程。
            if self.object_id != 0 {
                let _ = self.exit_thread();
            }
            let threads = &self.vm.metaspace.threads;
            let main = threads.main_id();
            if main != 0 {
                threads.finish(main);
            }
        }
        result.map(|entry| (self.object_id, entry))
    }

    fn report_startup_exception(&mut self, id: u32) {
        // 入口初始化失败时还没进入 run_entry。保活原异常，交给 JDK 打印完整原因链。
        let class = self.vm.heap.get_class(id) as usize;
        if self.object_id != 0 {
            self.vm
                .metaspace
                .threads
                .set_pending(self.object_id, Some(id));
            eprint!("Exception in thread \"main\" ");
            if self
                .vm
                .boot_call("java/lang/Throwable", "printStackTrace", "()V", &[id])
                .is_ok()
            {
                return;
            }
        }
        let name = &self.vm.metaspace.classes[class].class_name;
        eprintln!("JVM startup failed: {}", name.replace('/', "."));
    }

    fn main_entry(
        &mut self,
        main_class_path: String,
        args: Vec<String>,
    ) -> Result<StackFrame, Throwable> {
        self.object_id = self.vm.bootstrap()?;
        let mut bootstrap = Vec::new();
        let Vm { heap, metaspace } = &mut self.vm;
        // 先校验入口，避免无效的启动请求执行应用的静态初始化代码。
        let class = find_class(&main_class_path, &mut bootstrap, heap, metaspace)?.id;
        let entry = metaspace
            .lookup_method(class, "main", "([Ljava/lang/String;)V")
            .filter(|&index| {
                let flags = metaspace.method_at(index).access_flag;
                MethodAccessFlag::Public.is_set(flags) && MethodAccessFlag::Static.is_set(flags)
            })
            .ok_or_else(|| {
                JvmError::no_such_method(
                    &main_class_path,
                    "main",
                    "Missing public static void main(String[])",
                )
            })?;

        // main 可以继承自父类，仍需初始化命令行指定的类。
        init_class_id(class, &mut bootstrap, heap, metaspace)?;
        let args = crate::utils::java::string_array(args, &mut bootstrap, heap, metaspace)?;
        let method = metaspace.method_at(entry);
        let entry = if MethodAccessFlag::Native.is_set(method.access_flag) {
            StackFrame::native_entry(method, Reference(args))
        } else {
            let mut frame = create_stack_frame(method).ok_or_else(|| {
                JvmError::class_format(&main_class_path, "Missing Code for main", None)
            })?;
            frame.store_local(0, Reference(args))?;
            frame
        };
        metaspace.threads.set_pending(self.object_id, Some(args));
        Ok(entry)
    }

    fn thread_method(&mut self, name: &str, args: &[StackFrameValue]) -> Result<(), Throwable> {
        let desc = if args.is_empty() {
            "()V"
        } else {
            "(Ljava/lang/Throwable;)V"
        };
        let mut entry = self
            .vm
            .metaspace
            .get_method_from_pool("java/lang/Thread", name, desc)
            .and_then(create_stack_frame)
            .ok_or_else(|| JvmError::no_such_method("java/lang/Thread", name, desc))?;
        entry.store_local(0, Reference(self.object_id))?;
        for (index, &arg) in args.iter().enumerate() {
            entry.store_local(index + 1, arg)?;
        }
        self.run(entry)
    }

    // 主线程与子线程都由 JDK 分派未捕获异常，退出时解除线程组、ThreadLocal 等引用。
    pub fn run_entry(&mut self, entry: StackFrame) -> Result<(), Throwable> {
        let result = self.run(entry);
        if let Err(Throwable::JavaObject(id)) = &result {
            if let Err(error) = self.thread_method("dispatchUncaughtException", &[Reference(*id)]) {
                eprintln!("Uncaught exception handler failed: {error:?}");
            }
        }
        result.and(self.exit_thread())
    }

    fn exit_thread(&mut self) -> Result<(), Throwable> {
        let exit = self.thread_method("exit", &[]);
        // 线程表移除记录后，Java 仍靠此字段区分 TERMINATED 和 NEW。
        let vm = &mut self.vm;
        vm.heap.roots.start();
        let class = &vm.metaspace.classes[vm.metaspace.class_id("java/lang/Thread")];
        let offset = class.field_info["threadStatus"].offset;
        vm.heap.put_field_i32(self.object_id, offset, 0x0002);
        vm.heap.roots.finish();
        exit
    }

    pub fn run(&mut self, mut entry: StackFrame) -> Result<(), Throwable> {
        entry.thread_object = self.object_id;
        self.stack.push(entry);
        let Vm { heap, metaspace } = &mut self.vm;
        heap.roots.start();
        metaspace.threads.set_pending(self.object_id, None);
        let result = do_opcode(&mut self.stack, heap, metaspace);
        if let Err(Throwable::JavaObject(id)) = &result {
            metaspace.threads.set_pending(self.object_id, Some(*id));
        }
        heap.roots.finish();
        // 异常分发本身失败时也不保留旧帧，避免报告异常时恢复已终止的入口。
        self.stack.clear();
        result
    }
}
