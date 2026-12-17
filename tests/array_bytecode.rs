use tomato::{
    classfile::class::{Class, ConstantPoolInfo as Cp},
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{self, Int},
    },
    interpreter::instructions::opcode_array::*,
    runtime::vm::Vm,
};

fn malformed(code: &[u8], values: &[StackFrameValue]) {
    let mut vm = Vm::create();
    let mut class = Class::new();
    class.constant_pool = vec![
        Cp::Integer(0),
        Cp::Class(2),
        Cp::Utf8("[[I".into()),
        Cp::Class(4),
        Cp::Utf8("[L".into()),
    ];
    vm.metaspace.classes.push(class);
    let mut frame = StackFrame::new(
        0,
        3,
        0,
        code.to_vec(),
        "run".into(),
        "()V".into(),
        "Test".into(),
    );
    frame.op_stack.extend_from_slice(values);
    let mut stack = vec![frame];
    let instruction = match code[0] {
        0xbc => newarray,
        0xbd => anewarray,
        0xc5 => multianewarray,
        0x2e => iaload,
        0x4f => iastore,
        _ => unreachable!(),
    };
    let result = instruction(&mut stack, &mut vm.heap, &mut vm.metaspace);
    assert!(matches!(
        result,
        Err(Throwable::Error(JvmError::ClassFormatError { .. }))
    ));
    assert_eq!(stack[0].pc, 0);
}

#[test]
fn creation_rejects_bad_type_codes_indices_and_missing_dimensions() {
    for code in [
        &[0xbc][..],
        &[0xbc, 12],
        &[0xbd, 0],
        &[0xbd, 0, 99],
        &[0xbd, 0, 2],
        &[0xc5, 0, 1],
        &[0xc5, 0, 3, 1],
        &[0xc5, 0, 1, 0],
        &[0xc5, 0, 1, 3],
        &[0xc5, 0, 1, 2],
    ] {
        malformed(code, &[Int(2)]);
    }
}

#[test]
fn array_instructions_reject_missing_operands_and_non_references() {
    malformed(&[0xbc, 10], &[]);
    malformed(&[0xbd, 0, 1], &[]);
    malformed(&[0x2e], &[]);
    malformed(&[0x2e], &[Int(1), Int(0)]);
    malformed(&[0x4f], &[Int(1), Int(0)]);
    malformed(&[0x4f], &[Int(1), Int(0), Int(42)]);
}
