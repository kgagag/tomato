use log::info;
use std::time::Instant;
use tomato::classloader::class_loader;
use tomato::{
    common::error::Throwable,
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
    if let Some(mode) = vm_options
        .iter()
        .rev()
        .find_map(|arg| arg.strip_prefix("-Xgc:"))
    {
        match mode {
            "full" => (),
            "concurrent" => vm.heap.enable_concurrent_gc().unwrap_or_else(|err| {
                eprintln!("Cannot start concurrent GC: {err}");
                std::process::exit(1);
            }),
            _ => {
                eprintln!("Unknown GC mode: {mode} (expected full or concurrent)");
                std::process::exit(2);
            }
        }
    }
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
    let threads = vm.metaspace.threads.clone();
    let mut thread = JavaThread::new(vm.into_shared(), 0);
    let (main_thread, entry) = thread.prepare_main(main_class_path, args)?;
    let start = Instant::now();
    let result = thread.run_entry(entry);
    threads.finish(main_thread);
    threads.await_non_daemons();
    if report_jit {
        thread.metaspace().report_jit_stats();
    }
    result?;
    info!("执行时间: {:?}", start.elapsed().as_nanos());
    Ok(())
}
