use super::*;

fn method() -> (Function, Value) {
    let mut f = Function::new();
    f.params.extend([I64; 3]);
    let entry = f.create_block();
    f.switch_to_block(entry);
    f.append_block_params_for_function_params(entry);
    let ptr = f.block_params(entry)[0];
    (f, ptr)
}

#[test]
fn rejects_mismatched_block_arguments_and_missing_definitions() {
    let (mut f, ptr) = method();
    let yes = f.create_block();
    let no = f.create_block();
    let join = f.create_block();
    f.brif(ptr, yes, &[], no, &[]);
    f.switch_to_block(yes);
    let n = f.load(I32, Memory::Plain, ptr, 0);
    f.jump(join, &[n]);
    f.switch_to_block(no);
    let edge = f.jump(join, &[ptr]);
    f.switch_to_block(join);
    let result = f.append_block_param(join, I32);
    f.return_(&[result]);
    assert_eq!(Allocation::new(&f).err(), Some("branch-arguments"));
    f.insts[edge].edges[0].args[0] = n;
    assert_eq!(Allocation::new(&f).err(), Some("undefined-value"));
}

#[test]
fn only_preserve_registers_on_paths_that_call() {
    let (mut f, ptr) = method();
    let slow = f.create_block();
    let fast = f.create_block();
    let shared = f.load(I32, Memory::Plain, ptr, 4);
    let fast_only = f.load(I32, Memory::Plain, ptr, 0);
    f.brif(shared, slow, &[], fast, &[]);
    f.switch_to_block(slow);
    let call = f.call(Target::Kernel(0), &[], &[I32]);
    let result = f.iadd(f.first_result(call), shared);
    f.return_(&[result]);
    f.switch_to_block(fast);
    f.return_(&[fast_only]);

    let alloc = Allocation::new(&f).unwrap();
    assert!(matches!(alloc.places[fast_only], Place::Reg(4..=15)));
    assert!(matches!(alloc.places[shared], Place::Reg(19..=28)));
    assert_eq!(alloc.places[fast_only], alloc.places[f.first_result(call)]);
}

#[test]
fn pair_saves_use_the_same_slots_as_single_saves() {
    let mut a = Asm::default();
    a.saved_regs(false, &[19, 20], 65);
    a.saved_regs(true, &[19, 20], 65);
    // stp/ldp x20, x19, [sp, #504]
    assert_eq!(a.0, [0xa91fcff4, 0xa95fcff4]);
    for load in [false, true] {
        let mut actual = Asm::default();
        actual.saved_regs(load, &[19, 20, 21], 66);
        let mut expected = Asm::default();
        expected.stack(load, 19, 65);
        expected.stack(load, 20, 64);
        expected.stack(load, 21, 63);
        assert_eq!(actual.0, expected.0);
    }
}

#[test]
fn arithmetic_shifts_mask_the_distance_and_use_one_instruction() {
    let mut a = Asm::default();
    assert!(a.immediate(Op::Sshr, I32, 9, 10, -1));
    assert!(a.immediate(Op::Sshr, I64, 9, 10, 72));
    assert_eq!(a.0, [0x131f7d49, 0x9348fd49]); // asr w9,w10,#31 和 asr x9,x10,#8
}

#[test]
fn negative_and_shifted_compares_fit_one_instruction() {
    let mut a = Asm::default();
    assert!(a.compare_imm(asm::X, 9, -1));
    assert!(a.compare_imm(0, 9, 4096));
    for n in [4097, -4097, 1 << 24, i64::MIN] {
        assert!(!a.compare_imm(asm::X, 9, n));
    }
    assert_eq!(a.0, [0xb100053f, 0x7140053f]); // cmn x9, #1 和 cmp w9, #4096
}

#[test]
fn branch_range_is_checked_before_publication() {
    let mut a = Asm(vec![0x34000000]);
    assert!(a.branch(0, 1 << 18, true).is_err());
    assert!(a.branch(0, 1 << 25, false).is_err());
    a.branch(0, 3, true).unwrap();
    assert_eq!(a.0, [0x34000060]);
}
