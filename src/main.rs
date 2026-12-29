use log::info;
use std::process::ExitCode;
use std::time::Instant;
use tomato::classloader::class_loader;
use tomato::{
    common::error::Throwable,
    runtime::vm::{JavaThread, Vm},
    utils::java_cmd::JavaCommand,
};

fn fail(status: u8, message: impl std::fmt::Display) -> ExitCode {
    eprintln!("{message}");
    ExitCode::from(status)
}

fn main() -> ExitCode {
    env_logger::Builder::from_default_env()
        .format_timestamp(Some(env_logger::TimestampPrecision::Millis))
        .format_module_path(true)
        .init();
    let mut cmd = JavaCommand::parse();
    let limit = match cmd.heap_limit() {
        Ok(limit) => limit,
        Err(message) => return fail(1, message),
    };
    // 返回退出码，让 Boot 临时目录在参数错误和启动失败时也能正常释放。
    let (class, _boot_dir) = match cmd.jar_path {
        Some(path) => match class_loader::open_application(path) {
            Ok(app) => app,
            Err(message) => return fail(2, message),
        },
        None if cmd.vm_options.iter().any(|s| s == "-jar") => {
            return fail(2, "-jar 缺少 JAR 文件路径")
        }
        None => (
            cmd.main_class
                .unwrap_or_else(|| "tomato/test/Test".into())
                .replace('.', "/"),
            None,
        ),
    };
    let mut vm = Vm::with_limit(limit);
    let vm_options = &mut cmd.vm_options;
    if let Some(mode) = vm_options
        .iter()
        .rev()
        .find_map(|arg| arg.strip_prefix("-Xgc:"))
    {
        match mode {
            "full" => (),
            "concurrent" => {
                if let Err(err) = vm.heap.enable_concurrent_gc() {
                    return fail(1, format_args!("Cannot start concurrent GC: {err}"));
                }
            }
            _ => {
                return fail(
                    2,
                    format_args!("Unknown GC mode: {mode} (expected full or concurrent)"),
                )
            }
        }
    }
    vm.heap.trace_gc = vm_options.iter().any(|s| s == "-verbose:gc");
    // -jar 是启动器参数，不属于 RuntimeMXBean.getInputArguments()。
    vm_options.retain(|arg| arg != "-jar");
    if let Err(message) = vm.metaspace.configure_jit(vm_options) {
        return fail(2, message);
    }
    match run(vm, class, cmd.app_args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Throwable::JavaObject(_)) => ExitCode::FAILURE,
        Err(error) => {
            let name = tomato::exception::class_name(&error).replace('/', ".");
            fail(1, format_args!("{name}: {}", error.message()))
        }
    }
}

fn run(vm: Vm, main_class_path: String, args: Vec<String>) -> Result<(), Throwable> {
    let report_jit = vm.metaspace.jit_stats_enabled();
    let threads = vm.metaspace.threads.clone();
    let mut thread = JavaThread::new(vm.into_shared(), 0);
    let entry = thread.prepare_main(main_class_path, args);
    let start = Instant::now();
    let result = entry.and_then(|(main_thread, entry)| {
        let result = thread.run_entry(entry);
        threads.finish(main_thread);
        result
    });
    threads.await_non_daemons();
    if report_jit {
        thread.metaspace().report_jit_stats();
    }
    thread.metaspace().report_intrinsics();
    result?;
    info!("执行时间: {:?}", start.elapsed().as_nanos());
    Ok(())
}
