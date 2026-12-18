use log::info;
use std::time::Instant;
use tomato::{
    classfile::class::MethodAccessFlag,
    classloader::class_loader,
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::create_stack_frame,
        value::StackFrameValue::Reference,
    },
    runtime::vm::{JavaThread, Vm},
    utils::java_cmd::JavaCommand,
};
fn main() {
    env_logger::Builder::from_default_env()
        .format_timestamp(Some(env_logger::TimestampPrecision::Millis))
        .format_module_path(true)
        .init();
    let cmd = JavaCommand::parse();
    let limit = cmd.heap_limit().unwrap_or_else(|message| {
        eprintln!("{message}");
        std::process::exit(1);
    });
    let trace_gc = cmd.vm_options.iter().any(|s| s == "-verbose:gc");
    let class = match cmd.jar_path {
        Some(path) => class_loader::open_application(path).unwrap_or_else(|message| {
            eprintln!("{message}");
            std::process::exit(2);
        }),
        None if cmd.vm_options.iter().any(|s| s == "-jar") => {
            eprintln!("-jar 缺少 JAR 文件路径");
            std::process::exit(2);
        }
        None => cmd.main_class.unwrap_or_else(|| "tomato/test/Test".into()).replace('.', "/"),
    };
    if let Err(error) = run(class, cmd.app_args, limit, trace_gc) {
        if !matches!(error, Throwable::JavaObject(_)) {
            let name = tomato::exception::class_name(&error).replace('/', ".");
            eprintln!("{name}: {}", error.message());
        }
        std::process::exit(1);
    }
}

fn run(main_class_path: String, args: Vec<String>, limit: usize, trace_gc: bool) -> Result<(), Throwable> {
    let mut vm = Vm::with_limit(limit);
    vm.heap.trace_gc = trace_gc;
    let mut bootstrap = Vec::new();
    for name in ["java/lang/TomatoStreams", "java/lang/Thread"] {
        class_loader::init_class(
            &name.into(),
            &mut bootstrap,
            &mut vm.heap,
            &mut vm.metaspace,
        )?;
    }
    tomato::exception::reserve_oom(&mut vm.heap, &mut vm.metaspace)?;
    let Reference(main_thread) = vm
        .metaspace
        .get_field_value_from_root(&"java/lang/Thread".into(), &"main".into())?
    else {
        return Err(Exception::IllegalStateException("Missing main thread".into()).into());
    };
    let threads = vm.metaspace.threads.clone();
    threads.register_main(main_thread);
    let runtime = vm.into_shared();
    let entry = {
        let mut guard = runtime.lock().expect("runtime lock poisoned");
        let Vm { heap, metaspace } = &mut *guard;
        let class = class_loader::init_class(&main_class_path, &mut bootstrap, heap, metaspace)?;
        class
            .method_info
            .iter()
            .find(|m| {
                m.method_name == "main"
                    && m.descriptor == "([Ljava/lang/String;)V"
                    && MethodAccessFlag::Static.is_set(m.access_flag)
            })
            .and_then(create_stack_frame)
    };
    let Some(mut entry) = entry else {
        return Err(JvmError::no_such_method(
            main_class_path,
            "main",
            "Missing static main(String[])",
        )
        .into());
    };

    {
        let mut guard = runtime.lock().expect("runtime lock poisoned");
        let Vm { heap, metaspace } = &mut *guard;
        let slot = entry.local.first_mut()
            .ok_or_else(|| JvmError::class_format(&main_class_path, "Missing main argument slot", None))?;
        let args = tomato::utils::java::main_args(args, &mut bootstrap, heap, metaspace)?;
        *slot = Reference(args);
        threads.set_pending(main_thread, Some(args));
    }
    let mut thread = JavaThread::new(runtime, main_thread);
    let start = Instant::now();
    let result = thread.run(entry);
    if let Err(Throwable::JavaObject(id)) = &result {
        // 先取出报告方法的栈帧，释放锁后再进入解释器。
        let report = thread
            .runtime
            .lock()
            .expect("runtime lock poisoned")
            .metaspace
            .get_method_from_pool(
                &"java/lang/TomatoStreams".into(),
                &"uncaught".into(),
                &"(Ljava/lang/Throwable;)V".into(),
            )
            .and_then(create_stack_frame);
        let printed = report.is_some_and(|mut frame| {
            frame.local[0] = Reference(*id);
            thread.run(frame).is_ok()
        });
        if !printed {
            let vm = thread.runtime.lock().expect("runtime lock poisoned");
            let class = &vm.metaspace.classes[vm.heap.get_class(*id) as usize];
            eprintln!(
                "Exception in thread \"main\" {}",
                class.class_name.replace('/', ".")
            );
        }
    }
    threads.finish(main_thread);
    threads.await_non_daemons();
    result?;
    info!("执行时间: {:?}", start.elapsed().as_nanos());
    Ok(())
}
