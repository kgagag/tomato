use log::info;
use std::{env, time::Instant, vec};
use tomato::{
    classloader::class_loader,
    common::{error::Throwable, stack_frame::create_stack_frame},
    interpreter::instructions::op_code::op_code::do_opcode,
    runtime::{heap, metaspace, vm::Vm}, utils::java_cmd::JavaCommand,
};
fn main() {
    unsafe { env::set_var("RUST_LOG", "DEBUG") };
    unsafe { std::env::set_var("RUST_BACKTRACE", "1") }
    env_logger::Builder::from_default_env()
        .format_timestamp(Some(env_logger::TimestampPrecision::Millis))
        .format_module_path(true)
        .init();
    let cmd = JavaCommand::parse();
    let result = if cmd.main_class.is_none() && cmd.jar_path.is_none() {
        println!("请指定要执行的类名或jar包路径");
        run(String::from("tomato/test/Test"))
    } else if let Some(class) = cmd.main_class {
        println!("aaaa");
        run(class)
    } else {
        return;
    };
    if let Err(error) = result {
        if !matches!(error, Throwable::JavaObject(_)) {
            eprintln!("{}: {}", error.type_name(), error.message());
        }
        std::process::exit(1);
    }
}

/***
 * 虚拟机启动方法
 */
pub fn run(main_class_path: String) -> Result<(), Throwable> {
    let mut vm: Vm = Vm::create();
    class_loader::find_class(
        &"java/lang/TomatoStreams".into(), &mut Vec::new(), &mut vm.heap, &mut vm.metaspace,
    )?;
    let class = class_loader::find_class(
        &main_class_path,
        &mut Vec::new(),
        &mut vm.heap,
        &mut vm.metaspace,
    )?;
    for method_info in &class.method_info {
        if method_info.method_name == "main" && method_info.descriptor == "([Ljava/lang/String;)V" {
            let stack_frame = create_stack_frame(&method_info.clone()).unwrap();
            let vm_stack_id = vm.push_stack_frame(stack_frame);
            let vm_stack: &mut Vec<tomato::common::stack_frame::StackFrame> = vm.vm_stack.get_mut(&vm_stack_id).unwrap();
            let heap = &mut vm.heap;
            let metaspace: &mut metaspace::Metaspace = &mut vm.metaspace;
            let start = Instant::now();
            let result = do_opcode(vm_stack, heap, metaspace);
            if let Err(Throwable::JavaObject(id)) = &result {
                let report = metaspace.get_method_from_pool(
                    &"java/lang/TomatoStreams".into(), &"uncaught".into(),
                    &"(Ljava/lang/Throwable;)V".into(),
                ).and_then(create_stack_frame);
                let printed = report.is_some_and(|mut frame| {
                    frame.local[0] = tomato::common::value::StackFrameValue::Reference(*id);
                    do_opcode(&mut vec![frame], heap, metaspace).is_ok()
                });
                if !printed {
                    // 当堆空间不足以格式化堆栈时，至少保留异常类型。
                    let class = &metaspace.classes[heap.get_class(*id) as usize];
                    eprintln!("Exception in thread \"main\" {}", class.class_name.replace('/', "."));
                }
            }
            result?;
            let duration = start.elapsed();
            info!("执行时间: {:?}", duration.as_nanos());
            break;
        }
    }
    return Ok(());
}
