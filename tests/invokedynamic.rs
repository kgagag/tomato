use std::io::Cursor;
use tomato::{
    classfile::class::{AttributeInfo, BootstrapMethod, Class, ConstantPoolInfo as Cp},
    classloader::class_loader::get_attribute,
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::Int,
    },
    interpreter::instructions::opcode_invokedynamic::invokedynamic,
    runtime::vm::Vm,
};

fn frame(code: Vec<u8>) -> StackFrame {
    StackFrame::new(0, 2, 0, code, "run".into(), "()V".into(), "Test".into())
}

#[test]
fn truncated_or_nonzero_reserved_bytes_do_not_consume_arguments() {
    let mut vm = Vm::create();
    vm.metaspace.classes.push(Class::new());
    for code in [
        vec![0xba, 0, 1, 0],
        vec![0xba, 0, 1, 1, 0],
        vec![0xba, 0, 1, 0, 1],
    ] {
        let mut stack = vec![frame(code)];
        stack[0].op_stack.push(Int(42));
        let result = invokedynamic(&mut stack, &mut vm.heap, &mut vm.metaspace);
        assert!(matches!(
            result,
            Err(Throwable::Error(JvmError::ClassFormatError { .. }))
        ));
        assert_eq!(stack[0].pc, 0);
        assert_eq!(stack[0].op_stack, vec![Int(42)]);
    }
}

#[test]
fn invalid_bootstrap_argument_count_is_a_class_format_error() {
    let cp = vec![Cp::Utf8("".into()), Cp::Utf8("BootstrapMethods".into())];
    // 属性体声明一个引导方法、两个参数，实际只有一个参数。
    let mut attribute = Cursor::new(vec![0, 1, 0, 0, 0, 8, 0, 1, 0, 2, 0, 2, 0, 3]);
    let result = get_attribute(&cp, 1, &mut attribute);
    assert!(matches!(
        result,
        Err(Throwable::Error(JvmError::ClassFormatError { .. }))
    ));
}

#[test]
fn bootstrap_failure_is_cached_per_instruction_not_per_pool_entry() {
    let mut vm = Vm::create();
    let mut class = Class::new();
    class.constant_pool = vec![
        Cp::Utf8("".into()),
        Cp::NameAndType(2, 3),
        Cp::Utf8("run".into()),
        Cp::Utf8("()Ljava/lang/Runnable;".into()),
        Cp::MethodHandle(6, 5),
        Cp::Methodref(6, 1),
        Cp::Class(7),
        Cp::Utf8("Unsupported".into()),
    ];
    class.constant_pool.resize(257, Cp::Integer(0));
    class.constant_pool.push(Cp::InvokeDynamic(0, 1));
    class
        .attribute_info
        .push(AttributeInfo::BootstrapMethods(vec![BootstrapMethod {
            handle: 4,
            arguments: vec![],
        }]));
    vm.metaspace.classes.push(class);
    let mut stack = vec![frame(vec![0xba, 1, 1, 0, 0, 0xba, 1, 1, 0, 0])];
    let first = invokedynamic(&mut stack, &mut vm.heap, &mut vm.metaspace).unwrap_err();
    assert!(matches!(
        first,
        Throwable::Error(JvmError::BootstrapMethodError { .. })
    ));
    // 修改测试用常量池，验证旧调用点不再链接，新调用点仍会读取它。
    vm.metaspace.classes[0].constant_pool[257] = Cp::Integer(0);
    assert_eq!(
        invokedynamic(&mut stack, &mut vm.heap, &mut vm.metaspace),
        Err(first)
    );
    stack[0].pc = 5;
    let second = invokedynamic(&mut stack, &mut vm.heap, &mut vm.metaspace);
    assert!(matches!(
        second,
        Err(Throwable::Error(JvmError::ClassFormatError { .. }))
    ));
}
