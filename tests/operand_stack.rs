use tomato::{
    common::{
        stack_frame::StackFrame,
        value::StackFrameValue::{self, Double, Int, Long},
    },
    interpreter::instructions::{opcode_dup::*, opcode_pop::pop2, opcode_swap::swap},
};

fn frame(values: &[StackFrameValue]) -> StackFrame {
    let mut f = StackFrame::new(0, 8, 0, vec![], "test".into(), "()V".into(), "Test".into());
    f.op_stack.extend_from_slice(values);
    f
}

#[test]
fn reused_buffers_start_with_empty_operands_and_uninitialized_locals() {
    use tomato::interpreter::instructions::opcode_return::_return;
    use StackFrameValue::{Reference, Uninitialized, WideTail};

    let mut old = frame(&[Reference(42)]);
    old.local = vec![Long(1), WideTail, Reference(7)];
    let locals = old.local.as_ptr();
    let operands = old.op_stack.as_ptr();
    _return(&mut vec![old]).unwrap();

    let new = StackFrame::new(0, 1, 2, vec![], "next".into(), "()V".into(), "Test".into());
    assert_eq!(new.local.as_ptr(), locals);
    assert_eq!(new.op_stack.as_ptr(), operands);
    assert_eq!(new.local, [Uninitialized, Uninitialized]);
    assert!(new.op_stack.is_empty());
}

#[test]
fn dup2_x2_keeps_all_four_legal_stack_shapes() {
    for below in [vec![Long(1)], vec![Int(1), Int(2)]] {
        for top in [vec![Double(3.5)], vec![Int(3), Int(4)]] {
            let mut f = frame(&[vec![Int(0)], below.clone(), top.clone()].concat());
            dup2_x2(&mut f).unwrap();
            assert_eq!(
                f.op_stack,
                [vec![Int(0)], top.clone(), below.clone(), top].concat()
            );
            assert_eq!(f.pc, 1);
        }
    }
}

#[test]
fn pop2_and_swap_preserve_the_lower_stack() {
    let mut f = frame(&[Long(1), Int(2), Int(3)]);
    swap(&mut f).unwrap();
    assert_eq!(f.op_stack, vec![Long(1), Int(3), Int(2)]);
    pop2(&mut f).unwrap();
    assert_eq!(f.op_stack, vec![Long(1)]);
    pop2(&mut f).unwrap();
    assert!(f.op_stack.is_empty());
    assert_eq!(f.pc, 3);
}

#[test]
fn dup_x2_accepts_a_wide_value_below_the_top() {
    let mut f = frame(&[Long(1), Int(2)]);
    dup_x2(&mut f).unwrap();
    assert_eq!(f.op_stack, vec![Int(2), Long(1), Int(2)]);
    assert!(swap(&mut f).is_err());
    assert!(pop2(&mut f).is_err());
    assert_eq!(f.pc, 1);
}
