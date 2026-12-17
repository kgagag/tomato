use tomato::{
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    interpreter::instructions::{opcode_goto::goto_w, opcode_wide::wide},
};

fn frame(code: Vec<u8>) -> StackFrame {
    StackFrame::new(0, 2, 257, code, "test".into(), "()V".into(), "Test".into())
}

#[test]
fn wide_increment_uses_unsigned_index_and_signed_delta() {
    let mut f = frame(vec![0xc4, 0x84, 1, 0, 0x80, 0]);
    f.local[256] = StackFrameValue::Int(i32::MIN);
    wide(&mut f).unwrap();
    assert_eq!(f.local[256], StackFrameValue::Int(i32::MAX - 32767));
    assert_eq!(f.pc, 6);
}

#[test]
fn invalid_wide_operands_do_not_advance_pc() {
    for code in [
        vec![0xc4, 0x84, 1, 0, 1], // incomplete increment
        vec![0xc4, 0x16, 1, 0],    // second long slot out of bounds
        vec![0xc4, 0x15, 1, 1],    // index out of bounds
        vec![0xc4, 0x60, 0, 0],    // cannot widen iadd
    ] {
        let mut f = frame(code);
        assert!(matches!(
            wide(&mut f),
            Err(Throwable::Error(JvmError::ClassFormatError { .. }))
        ));
        assert_eq!(f.pc, 0);
    }
}

#[test]
fn goto_w_uses_the_opcode_address_in_both_directions() {
    let mut f = frame(vec![0; 40005]);
    f.code[0] = 0xc8;
    f.code[1..5].copy_from_slice(&40000_i32.to_be_bytes());
    f.code[40000] = 0xc8;
    f.code[40001..].copy_from_slice(&(-40000_i32).to_be_bytes());
    goto_w(&mut f).unwrap();
    assert_eq!(f.pc, 40000);
    goto_w(&mut f).unwrap();
    assert_eq!(f.pc, 0);
    f.code[1..5].copy_from_slice(&(-1_i32).to_be_bytes());
    assert!(goto_w(&mut f).is_err());
}
