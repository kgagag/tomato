use tomato::{
    classfile::class::{Class, ConstantPoolInfo},
    common::{stack_frame::StackFrame, value::StackFrameValue::Int},
    interpreter::instructions::opcode_ldc::ldc,
    runtime::vm::Vm,
};

#[test]
fn ldc_and_ldc_w_read_different_indices_and_advance_by_their_widths() {
    let mut vm = Vm::create();
    let mut class = Class::new();
    class.constant_pool = vec![ConstantPoolInfo::Integer(0); 258];
    class.constant_pool[1] = ConstantPoolInfo::Integer(42);
    class.constant_pool[257] = ConstantPoolInfo::Integer(-7);
    vm.metaspace.classes.push(class);
    let mut frames = vec![StackFrame::new(
        0,
        2,
        0,
        vec![0x12, 1, 0x13, 1, 1],
        "test".into(),
        "()V".into(),
        "Test".into(),
    )];
    ldc(&mut frames, &mut vm.heap, &mut vm.metaspace).unwrap();
    assert_eq!(frames[0].pc, 2);
    ldc(&mut frames, &mut vm.heap, &mut vm.metaspace).unwrap();
    assert_eq!(frames[0].pc, 5);
    assert_eq!(frames[0].op_stack, vec![Int(42), Int(-7)]);
}

#[test]
fn invalid_ldc_index_kind_and_truncated_operands_do_not_advance() {
    use ConstantPoolInfo as Cp;
    let mut vm = Vm::create();
    let mut class = Class::new();
    class.constant_pool = vec![
        Cp::Integer(0),
        Cp::Integer(1),
        Cp::Long(2),
        Cp::String(9),
        Cp::Class(1),
    ];
    vm.metaspace.classes.push(class);
    for code in [
        &[0x12][..],
        &[0x13, 0],
        &[0x14, 0],
        &[0x12, 0],
        &[0x13, 0, 9],
        &[0x14, 0, 1],
        &[0x12, 2],
        &[0x12, 3],
        &[0x12, 4],
    ] {
        let mut stack = vec![StackFrame::new(
            0,
            2,
            0,
            code.to_vec(),
            "test".into(),
            "()V".into(),
            "Test".into(),
        )];
        let err = ldc(&mut stack, &mut vm.heap, &mut vm.metaspace).unwrap_err();
        assert_eq!(err.type_name(), "VerifyError");
        assert_eq!(stack[0].pc, 0);
        assert!(stack[0].op_stack.is_empty());
    }
}
