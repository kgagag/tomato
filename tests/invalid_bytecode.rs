use tomato::{
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{self as Value, *},
    },
    interpreter::instructions::{
        opcode_compare::{if_acmpeq, ifeq, ifnull, lookupswitch, tableswitch},
        opcode_goto::goto,
        opcode_load::load,
        opcode_math::{dadd, fadd, iadd, iinc, ladd, lshl},
        opcode_push::{bipush, sipush},
        opcode_return::return_value,
        opcode_store::store,
        opcode_wide::wide,
    },
};

fn frame(code: &[u8], values: &[Value]) -> StackFrame {
    let mut f = StackFrame::new(
        0,
        4,
        5,
        code.to_vec(),
        "run".into(),
        "()V".into(),
        "Probe".into(),
    );
    f.op_stack.extend_from_slice(values);
    f
}

#[test]
fn cached_interface_layout_still_checks_wide_slots_and_array_types() {
    use tomato::{
        classfile::class::{Class, ConstantPoolInfo as Cp},
        interpreter::instructions::opcode_invoke::invokeinterface,
        runtime::vm::Vm,
    };
    let mut vm = Vm::create();
    let mut class = Class::new();
    class.constant_pool = vec![
        Cp::Unusable,
        Cp::InterfaceMethodref(2, 4),
        Cp::Class(3),
        Cp::Utf8("Op".into()),
        Cp::NameAndType(5, 6),
        Cp::Utf8("run".into()),
        Cp::Utf8("(JD[I)V".into()),
    ];
    vm.metaspace.classes.push(class);
    let wrong_array = vm.heap.create_basic_array(11, 1, 1).unwrap() as u32;
    // this、long、double、int[] 共占 6 个槽。第二次仍需识别传入的 long[]。
    for (slots, reason) in [
        (5, "Incorrect invokeinterface argument count"),
        (6, "Wrong reference argument type"),
    ] {
        let mut stack = vec![frame(
            &[0xb9, 0, 1, slots, 0],
            &[Null, Long(1), Double(2.0), Reference(wrong_array)],
        )];
        let error = invokeinterface(&mut stack, &mut vm.heap, &mut vm.metaspace).unwrap_err();
        assert!(matches!(error, Throwable::Error(JvmError::VerifyError {
            verification_error, ..
        }) if verification_error == reason));
        assert_eq!(stack[0].pc, 0);
    }
}

#[test]
fn underflow_identifies_the_instruction_and_method() {
    for values in [&[][..], &[Int(3)]] {
        let mut f = frame(&[0, 0x60], values);
        f.pc = 1;
        f.instruction_pc = 1;
        let Err(Throwable::Error(JvmError::VerifyError {
            bytecode_offset,
            class_name,
            message,
            verification_error,
        })) = iadd(&mut f)
        else {
            panic!("Expected VerifyError")
        };
        assert_eq!(class_name, "Probe");
        assert!(message.contains("run()V"));
        assert_eq!(bytecode_offset, 1);
        assert!(verification_error.contains("underflow"));
        assert_eq!(f.pc, 1);
    }
}

#[test]
fn arithmetic_and_reference_comparisons_reject_wrong_types() {
    for value in [Reference(1), Null, Long(1), Float(1.0), Double(1.0), U32(1)] {
        assert!(iadd(&mut frame(&[0x60], &[Int(1), value])).is_err());
    }
    assert!(ladd(&mut frame(&[0x61], &[Long(1), Int(2)])).is_err());
    assert!(fadd(&mut frame(&[0x62], &[Float(1.0), Double(1.0)])).is_err());
    assert!(dadd(&mut frame(&[0x63], &[Double(1.0), Float(1.0)])).is_err());
    assert!(ifnull(&mut frame(&[0xc6, 0, 0], &[Int(0)])).is_err());
    assert!(if_acmpeq(&mut frame(&[0xa5, 0, 0], &[Int(1), Reference(1)])).is_err());
}

#[test]
fn narrow_integers_and_long_shift_distances_follow_int_rules() {
    for (value, expected) in [
        (Byte(-1), -1),
        (Short(-2), -2),
        (Char(-1), 65535),
        (Boolean(true), 1),
    ] {
        assert_eq!(frame(&[], &[value]).pop_int().unwrap(), expected);
    }
    let mut f = frame(&[0x79], &[Long(1), Int(65)]);
    lshl(&mut f).unwrap();
    assert_eq!(f.op_stack, [Long(2)]);
    assert!(lshl(&mut frame(&[0x79], &[Long(1), Long(1)])).is_err());
}

#[test]
fn short_and_indexed_local_instructions_agree_for_all_five_types() {
    for (kind, value) in [
        Int(-7),
        Long(i64::MIN + 5),
        Float(1.5),
        Double(-1.75),
        Reference(3),
    ]
    .into_iter()
    .enumerate()
    {
        let kind = kind as u8;
        for index in 0..4 {
            let short_store = 0x3b + kind * 4 + index;
            let short_load = 0x1a + kind * 4 + index;
            let mut f = frame(
                &[
                    short_store,
                    0x15 + kind,
                    index,
                    0x36 + kind,
                    index,
                    short_load,
                ],
                &[value],
            );
            store(&mut f, short_store).unwrap();
            load(&mut f, 0x15 + kind).unwrap();
            assert_eq!(f.op_stack, [value]);
            store(&mut f, 0x36 + kind).unwrap();
            load(&mut f, short_load).unwrap();
            assert_eq!(f.op_stack, [value]);
            assert_eq!(f.pc, 6);
        }
    }
}

#[test]
fn invalid_local_access_does_not_advance_or_overwrite_slots() {
    for code in [&[0x15][..], &[0x15, 5], &[0x16, 4], &[0x19, 0]] {
        let mut f = frame(code, &[]);
        assert!(load(&mut f, code[0]).is_err());
        assert_eq!(f.pc, 0);
    }
    for code in [&[0x37][..], &[0x37, 4], &[0x36, 0]] {
        let mut f = frame(code, &[Long(7)]);
        assert!(store(&mut f, code[0]).is_err());
        assert_eq!(f.pc, 0);
        assert_eq!(f.local, [Uninitialized; 5]);
        assert_eq!(f.op_stack, [Long(7)]);
    }
    let mut f = frame(&[0xc4, 0x36, 0, 1], &[Null]);
    assert!(wide(&mut f).is_err());
    assert_eq!(f.pc, 0);
}

#[test]
fn truncated_operands_and_out_of_range_jumps_are_rejected() {
    assert!(bipush(&mut frame(&[0x10], &[])).is_err());
    assert!(sipush(&mut frame(&[0x11, 0], &[])).is_err());
    assert!(iinc(&mut frame(&[0x84, 0], &[])).is_err());
    assert!(iinc(&mut frame(&[0x84, 5, 1], &[])).is_err());
    assert!(ifeq(&mut frame(&[0x99, 0], &[Int(1)])).is_err());
    for code in [&[0xa7, 0][..], &[0xa7, 0, 3], &[0xa7, 255, 255]] {
        let mut f = frame(code, &[]);
        assert!(goto(&mut f).is_err());
        assert_eq!(f.pc, 0);
    }
}

fn switch(op: u8, words: &[i32]) -> StackFrame {
    let mut code = vec![op, 0, 0, 0];
    for n in words {
        code.extend_from_slice(&n.to_be_bytes());
    }
    frame(&code, &[Int(1)])
}

#[test]
fn switches_reject_truncation_overflow_and_duplicate_keys() {
    for words in [
        &[0][..],
        &[0, -1],
        &[0, i32::MAX],
        &[0, 2, 1, 0, 1, 0],
        &[0, 2, 2, 0, 1, 0],
    ] {
        assert!(lookupswitch(&mut switch(0xab, words)).is_err());
    }
    for words in [
        &[0, 1][..],
        &[0, 2, 1],
        &[0, 0, 1, 0],
        &[0, i32::MIN, i32::MAX],
    ] {
        assert!(tableswitch(&mut switch(0xaa, words)).is_err());
    }
}

#[test]
fn invalid_return_does_not_remove_the_callee() {
    for values in [&[][..], &[Null], &[Long(42)]] {
        let mut stack = vec![frame(&[], &[]), frame(&[0xac], values)];
        assert!(return_value(&mut stack, 0xac).is_err());
        assert_eq!(stack.len(), 2);
        assert!(stack[0].op_stack.is_empty());
    }
    assert!(return_value(&mut vec![frame(&[0xac], &[Int(1)])], 0xac).is_err());
}

#[test]
fn wide_locals_keep_their_type_and_cannot_be_recombined() {
    // 写入相邻的 long 后，不能把前一个 long 的第一槽和后一个的第一槽拼在一起。
    let mut f = frame(&[0x3f, 0x40, 0x1e, 0x1f], &[Long(8), Long(7)]);
    store(&mut f, 0x3f).unwrap();
    store(&mut f, 0x40).unwrap();
    assert!(load(&mut f, 0x1e).is_err());
    assert_eq!(f.pc, 2);
    f.pc = 3;
    load(&mut f, 0x1f).unwrap();
    assert_eq!(f.op_stack, [Long(8)]);

    let mut f = frame(&[0xc4, 0x39, 0, 1, 0xc4, 0x16, 0, 1], &[Double(-0.0)]);
    wide(&mut f).unwrap();
    assert!(wide(&mut f).is_err());
    assert!(f.op_stack.is_empty());
    assert_eq!(f.pc, 4);
}

#[test]
fn uninitialized_locals_cannot_be_loaded_or_incremented() {
    for op in [0x1a, 0x1e, 0x22, 0x26, 0x2a] {
        assert!(load(&mut frame(&[op], &[]), op).is_err());
    }
    assert!(iinc(&mut frame(&[0x84, 0, 1], &[])).is_err());
    assert!(wide(&mut frame(&[0xc4, 0x84, 0, 0, 0, 1], &[])).is_err());
}

#[test]
fn string_conversion_rejects_arrays_before_using_their_length_as_a_class_id() {
    let mut vm = tomato::runtime::vm::Vm::create();
    let array = vm.heap.create_basic_array(5, 16, 1).unwrap();
    let err = tomato::utils::java::string_units(array as u32, &vm.heap, &vm.metaspace).unwrap_err();
    assert_eq!(err.type_name(), "IllegalArgumentException");
}

#[test]
fn native_arguments_distinguish_missing_wrong_and_null_values() {
    use tomato::{
        native::{native_object::hash_code, native_system::array_copy},
        runtime::vm::Vm,
    };
    let mut vm = Vm::create();
    for values in [&[][..], &[Int(0)]] {
        let mut f = frame(&[], values);
        assert_eq!(
            hash_code(&mut f, &vm.heap).unwrap_err().type_name(),
            "VerifyError"
        );
    }
    let mut f = frame(&[], &[Null]);
    hash_code(&mut f, &vm.heap).unwrap();
    assert_eq!(f.op_stack, [Int(0)]);
    for (args, expected) in [
        (&[Int(0), Null, Int(0), Int(0)][..], "VerifyError"),
        (&[Null, Int(0), Null, Int(0), Long(0)], "VerifyError"),
        (
            &[Null, Int(0), Null, Int(0), Int(0)],
            "NullPointerException",
        ),
    ] {
        let err = array_copy(&mut frame(&[], args), &mut vm.heap, &vm.metaspace).unwrap_err();
        assert_eq!(err.type_name(), expected);
    }
}

#[test]
fn in_place_operations_preserve_the_stack_prefix_and_operand_order() {
    use tomato::interpreter::instructions::{
        opcode_compare::{dcmpg, fcmpl, if_icmplt},
        opcode_convert::{i2c, i2l},
        opcode_math::{idiv, isub, lneg},
    };
    let prefix = Reference(42);
    let mut f = frame(&[0x64, 0x92, 0x85, 0x75], &[prefix, Byte(-1), Short(2)]);
    isub(&mut f).unwrap();
    assert_eq!(f.op_stack, [prefix, Int(-3)]);
    i2c(&mut f).unwrap();
    i2l(&mut f).unwrap();
    lneg(&mut f).unwrap();
    assert_eq!(f.op_stack, [prefix, Long(-65533)]);
    assert_eq!(f.pc, 4);

    let mut f = frame(&[0x60], &[prefix, Int(i32::MAX), Int(1)]);
    iadd(&mut f).unwrap();
    assert_eq!(f.op_stack, [prefix, Int(i32::MIN)]);
    let mut f = frame(&[0x6c], &[prefix, Int(7), Int(0)]);
    assert!(idiv(&mut f).is_err());
    assert_eq!(f.op_stack, [prefix, Int(7), Int(0)]);
    assert_eq!(f.pc, 0);

    let mut f = frame(&[0x95], &[prefix, Float(f32::NAN), Float(1.0)]);
    fcmpl(&mut f).unwrap();
    assert_eq!(f.op_stack, [prefix, Int(-1)]);
    let mut f = frame(&[0x98], &[prefix, Double(1.0), Double(f64::NAN)]);
    dcmpg(&mut f).unwrap();
    assert_eq!(f.op_stack, [prefix, Int(1)]);
    let mut f = frame(&[0xa1, 0, 4, 0, 0], &[prefix, Int(1), Int(3)]);
    if_icmplt(&mut f).unwrap();
    assert_eq!((f.pc, f.op_stack), (4, vec![prefix]));
}

#[test]
fn signed_immediates_produce_int_operands() {
    let mut f = frame(&[0x10, 0x80, 0x11, 0xff, 0xff, 0x60], &[]);
    bipush(&mut f).unwrap();
    sipush(&mut f).unwrap();
    assert_eq!(f.op_stack, [Int(-128), Int(-1)]);
    iadd(&mut f).unwrap();
    assert_eq!(f.op_stack, [Int(-129)]);
}
