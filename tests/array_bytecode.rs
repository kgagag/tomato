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

fn malformed(code: &[u8], values: &[StackFrameValue]) -> Throwable {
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
    let result = match code[0] {
        0xbc => newarray(&mut stack, &mut vm.heap, &mut vm.metaspace),
        0xbd => anewarray(&mut stack, &mut vm.heap, &mut vm.metaspace),
        0xc5 => multianewarray(&mut stack, &mut vm.heap, &mut vm.metaspace),
        0x2e => iaload(&mut stack, &mut vm.heap, &mut vm.metaspace),
        0x4f => iastore(&mut stack, &mut vm.heap, &mut vm.metaspace),
        _ => unreachable!(),
    };
    assert_eq!(stack[0].pc, 0);
    result.unwrap_err()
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
        assert!(matches!(
            malformed(code, &[Int(2)]),
            Throwable::Error(JvmError::ClassFormatError { .. })
        ));
    }
}

#[test]
fn array_instructions_reject_missing_operands_and_non_references() {
    let verify = |code: &[u8], values: &[StackFrameValue]| {
        assert!(matches!(
            malformed(code, values),
            Throwable::Error(JvmError::VerifyError { .. })
        ));
    };
    verify(&[0xbc, 10], &[]);
    verify(&[0xbd, 0, 1], &[]);
    verify(&[0x2e], &[]);
    verify(&[0x2e], &[Int(1), Int(0)]);
    verify(&[0x4f], &[Int(1), Int(0)]);
    verify(&[0x4f], &[Int(1), Int(0), Int(42)]);
}

#[test]
fn array_opcodes_check_element_type_even_for_same_width_values() {
    use tomato::runtime::{heap::Heap, metaspace::Metaspace};
    use StackFrameValue::{Double, Float, Long, Null, Reference};
    type Instruction = fn(&mut [StackFrame], &mut Heap, &mut Metaspace) -> Result<(), Throwable>;
    let loads: [Instruction; 8] = [
        iaload, laload, faload, daload, aaload, baload, caload, saload,
    ];
    let stores: [Instruction; 8] = [
        iastore, lastore, fastore, dastore, aastore, bastore, castore, sastore,
    ];
    let mut vm = Vm::create();
    for (atype, expected, value) in [
        (4, 5, Int(3)),
        (5, 6, Int(-1)),
        (6, 2, Float(1.5)),
        (7, 3, Double(-1.5)),
        (8, 5, Int(255)),
        (9, 7, Int(65535)),
        (10, 0, Int(-1)),
        (11, 1, Long(-1)),
        (12, 4, Null),
    ] {
        let array = if atype == 12 {
            vm.heap.create_reference_array(0, 1, 1, 12).unwrap()
        } else {
            vm.heap.create_basic_array(atype, 1, 1).unwrap()
        } as u32;
        for kind in 0..8 {
            for (instruction, write) in [(loads[kind], false), (stores[kind], true)] {
                let mut f =
                    StackFrame::new(0, 4, 0, vec![], "test".into(), "()V".into(), "Test".into());
                f.op_stack.extend([Reference(array), Int(0)]);
                if write {
                    f.op_stack.push(value);
                }
                let mut stack = vec![f];
                let before = vm.heap.get_array_element(array, 0);
                let result = instruction(&mut stack, &mut vm.heap, &mut vm.metaspace);
                if kind == expected {
                    result.unwrap();
                    assert_eq!(stack[0].pc, 1);
                } else {
                    assert_eq!(result.unwrap_err().type_name(), "VerifyError");
                    assert_eq!(stack[0].pc, 0);
                    assert_eq!(vm.heap.get_array_element(array, 0), before);
                }
            }
        }
    }
}
