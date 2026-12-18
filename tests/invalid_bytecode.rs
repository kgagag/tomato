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
        assert_eq!(f.local, [Byte(0); 5]);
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
