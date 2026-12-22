use log::info;
use std::time::Instant;
use tomato::{
    classfile::class::MethodAccessFlag,
    classloader::class_loader,
    common::{
        error::{JvmError, Throwable},
        stack_frame::create_stack_frame,
        value::StackFrameValue::Reference,
    },
    runtime::vm::{JavaThread, Vm},
    utils::java_cmd::JavaCommand,
};
fn main() -> std::process::ExitCode {
    env_logger::Builder::from_default_env()
        .format_timestamp(Some(env_logger::TimestampPrecision::Millis))
        .format_module_path(true)
        .init();
    let cmd = JavaCommand::parse();
    let limit = cmd.heap_limit().unwrap_or_else(|message| {
        eprintln!("{message}");
        std::process::exit(1);
    });
    let (class, _boot_dir) = match cmd.jar_path {
        Some(path) => class_loader::open_application(path).unwrap_or_else(|message| {
            eprintln!("{message}");
            std::process::exit(2);
        }),
        None if cmd.vm_options.iter().any(|s| s == "-jar") => {
            eprintln!("-jar 缺少 JAR 文件路径");
            std::process::exit(2);
        }
        None => (
            cmd.main_class
                .unwrap_or_else(|| "tomato/test/Test".into())
                .replace('.', "/"),
            None,
        ),
    };
    if let Err(error) = run(class, cmd.app_args, limit, cmd.vm_options) {
        if !matches!(error, Throwable::JavaObject(_)) {
            let name = tomato::exception::class_name(&error).replace('/', ".");
            eprintln!("{name}: {}", error.message());
        }
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

fn run(
    main_class_path: String,
    args: Vec<String>,
    limit: usize,
    mut vm_options: Vec<String>,
) -> Result<(), Throwable> {
    let mut vm = Vm::with_limit(limit);
    vm.heap.trace_gc = vm_options.iter().any(|s| s == "-verbose:gc");
    // -jar 是启动器参数，不属于 RuntimeMXBean.getInputArguments()。
    vm_options.retain(|arg| arg != "-jar");
    vm.metaspace
        .configure_jit(&vm_options)
        .unwrap_or_else(|message| {
            eprintln!("{message}");
            std::process::exit(2);
        });
    let report_jit = vm.metaspace.jit_stats_enabled();
    vm.metaspace.vm_options = vm_options;
    let runtime = vm.into_shared();
    let main_thread = {
        let mut vm = runtime.lock().unwrap();
        // 启动阶段还不能通过 Thread.dispatchUncaughtException 打印异常。
        vm.bootstrap().inspect_err(|error| {
            if let Throwable::JavaObject(id) = error {
                let class = &vm.metaspace.classes[vm.heap.get_class(*id) as usize];
                eprintln!("JVM startup failed: {}", class.class_name.replace('/', "."));
            }
        })?
    };
    let threads = runtime.lock().unwrap().metaspace.threads.clone();
    let mut bootstrap = Vec::new();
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
        let slot = entry.local.first_mut().ok_or_else(|| {
            JvmError::class_format(&main_class_path, "Missing main argument slot", None)
        })?;
        let args = tomato::utils::java::string_array(args, &mut bootstrap, heap, metaspace)?;
        *slot = Reference(args);
        threads.set_pending(main_thread, Some(args));
    }
    let mut thread = JavaThread::new(runtime, main_thread);
    let start = Instant::now();
    let result = thread.run_entry(entry);
    threads.finish(main_thread);
    threads.await_non_daemons();
    if report_jit {
        thread.runtime.lock().unwrap().metaspace.report_jit_stats();
    }
    result?;
    info!("执行时间: {:?}", start.elapsed().as_nanos());
    Ok(())
}
