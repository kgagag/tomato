use super::alloc::{Allocation, Place};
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

mod execution {
    use super::*;
    // 下面的入口只访问测试数组，不使用 Heap 和 Runtime。
    fn run(f: &Function, kernel: Option<&Function>, slots: &mut [u64]) -> i32 {
        let (_mapping, entry, _, _) =
            compile(f, kernel.map_or(&[], std::slice::from_ref), None, false).unwrap();
        // SAFETY: 三个参数都符合 Entry 约定，映射和槽位在调用期间存活。
        unsafe {
            entry(
                slots.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        }
    }
    #[test]
    fn jump_table_moves_each_edges_own_arguments() {
        let (mut f, ptr) = method();
        let index = f.load(I32, Memory::Plain, ptr, 0);
        let join = f.create_block();
        let default = f.create_block();
        let table = f.create_block();
        let inside = f.icmp_imm(IntCC::UnsignedLessThan, index, 6);
        f.brif(inside, table, &[], default, &[]);
        f.switch_to_block(default);
        let miss = f.iconst(I32, -1);
        f.return_(&[miss]);
        f.switch_to_block(table);
        let edges = (0..6)
            .map(|i| BlockCall {
                block: join,
                args: vec![f.iconst(I32, 11 + i)],
            })
            .collect();
        let jump = f.emit(Op::JumpTable, &[index], &[]);
        f.insts[jump].edges = edges;
        f.switch_to_block(join);
        let value = f.append_block_param(join, I32);
        f.return_(&[value]);
        for index in -1i32..=6 {
            let expected = if (0..6).contains(&index) {
                index + 11
            } else {
                -1
            };
            assert_eq!(run(&f, None, &mut [index as u64]), expected);
        }
    }

    #[test]
    fn start_bit_selects_exactly_one_bit_of_the_current_word() {
        let (mut f, ptr) = method();
        let id = f.load(I32, Memory::Plain, ptr, 8);
        let bit = f.start_bit(ptr, id);
        let result = f.ireduce(I32, bit);
        f.return_(&[result]);
        // ptr 已指向编号所在的位图字。高位不能改变字内索引。
        for id in [0, 1, 31, 32, 63, 64, 65, 127, 128, u32::MAX] {
            let mask = 1u64 << (id & 63);
            assert_eq!(run(&f, None, &mut [mask, id.into()]), 1);
            assert_eq!(run(&f, None, &mut [!mask, id.into()]), 0);
        }
    }

    #[test]
    fn indexed_load_folds_only_an_unshared_word_address() {
        for ty in [I32, I64] {
            for shared in [false, true] {
                let (mut f, ptr) = method();
                let index = f.load(ty, Memory::Plain, ptr, 0);
                let wide = if ty == I32 {
                    f.uextend(I64, index)
                } else {
                    index
                };
                let delta = f.ishl_imm(wide, 2);
                let address = f.iadd(ptr, delta);
                let word = f.load(I32, Memory::Java, address, 0);
                if shared {
                    f.store(address, ptr, 16);
                }
                f.return_(&[word]);
                f.fold_addresses();
                let load = &f.insts[f.value_def(word).inst().unwrap()];
                assert_eq!(load.op == Op::LoadIndexed, !shared);
                let mut data = [3, 0x1234_5678_90ab_cdef, 0];
                assert_eq!(run(&f, None, &mut data), 0x1234_5678);
                if shared {
                    assert_eq!(data[2], data.as_ptr() as u64 + 12);
                }
            }
        }
    }

    #[test]
    fn scaled_add_zero_extends_and_preserves_shared_values() {
        for shift in 0..=4 {
            let (mut f, ptr) = method();
            let base = f.load(I64, Memory::Plain, ptr, 0);
            let index = f.load(I32, Memory::Plain, ptr, 8);
            let wide = f.uextend(I64, index);
            let offset = f.imul_imm(wide, 1 << shift);
            let address = f.iadd(base, offset);
            f.store(address, ptr, 0);
            let shared = f.ishl_imm(base, shift);
            let sum = f.iadd(address, shared);
            f.store(shared, ptr, 8);
            f.store(sum, ptr, 16);
            let ok = f.iconst(I32, 0);
            f.return_(&[ok]);
            f.fold_addresses();
            assert_eq!(
                f.insts[f.value_def(address).inst().unwrap()].args,
                [base, index]
            );
            assert_eq!(f.insts[f.value_def(sum).inst().unwrap()].op, Op::Iadd);
            let mut data = [27, 0xdead_beef_8000_0007, 0];
            assert_eq!(run(&f, None, &mut data), 0);
            let expected = 27 + (0x8000_0007u64 << shift);
            assert_eq!(data, [expected, 27 << shift, expected + (27 << shift)]);
        }
    }

    #[test]
    fn rotates_loop_parameters_without_overwriting_inputs() {
        let (mut f, ptr) = method();
        let head = f.create_block();
        let done = f.create_block();
        let first = f.load(I32, Memory::Plain, ptr, 0);
        let a = f.iconst(I32, 1);
        let b = f.iconst(I32, 2);
        let c = f.iconst(I32, 3);
        f.jump(head, &[first, a, b, c]);
        f.switch_to_block(head);
        let [count, a, b, c] = std::array::from_fn(|_| f.append_block_param(head, I32));
        let left = f.iadd_imm(count, -1);
        f.brif(left, head, &[left, b, c, a], done, &[]);
        f.switch_to_block(done);
        f.return_(&[a]);
        for n in 1..9 {
            assert_eq!(run(&f, None, &mut [n]), ((n - 1) % 3 + 1) as i32);
        }
    }

    #[test]
    fn short_lived_sum_can_displace_a_later_input() {
        let (mut f, ptr) = method();
        let inputs: Vec<_> = (0..20)
            .map(|i| f.load(I64, Memory::Plain, ptr, i * 8))
            .collect();
        let extra = f.load(I64, Memory::Plain, ptr, 0);
        let first = f.iadd(extra, inputs[0]);
        let mut sum = first;
        for &input in &inputs[1..] {
            sum = f.iadd(sum, input);
        }
        f.store(sum, ptr, 0);
        let ok = f.iconst(I32, 0);
        f.return_(&[ok]);

        let alloc = Allocation::new(&f).unwrap();
        assert!(matches!(alloc.places[extra], Place::Reg(_)));
        assert!(matches!(alloc.places[inputs[19]], Place::Stack(_)));
        assert!(matches!(alloc.places[first], Place::Reg(_)));
        let mut values: Vec<u64> = (1..=20).collect();
        assert_eq!(run(&f, None, &mut values), 0);
        assert_eq!(values[0], 211);
    }

    #[test]
    fn compare_branches_use_flags_only_for_a_single_consumer() {
        for (cc, k, expected) in [
            (IntCC::Equal, 0, [1, 0, 0]),
            (IntCC::NotEqual, 0, [0, 1, 1]),
            (IntCC::UnsignedLessThan, 7, [1, 1, 0]),
            (IntCC::SignedLessThan, -1, [0, 0, 1]),
            (IntCC::UnsignedLessThan, -4096, [1, 1, 0]),
            (IntCC::SignedGreaterThan, -4096, [1, 1, 1]),
            (IntCC::UnsignedGreaterThan, 4096, [0, 0, 1]),
        ] {
            let (mut f, ptr) = method();
            let yes = f.create_block();
            let no = f.create_block();
            let x = f.load(I64, Memory::Plain, ptr, 0);
            let test = f.icmp_imm(cc, x, k);
            f.brif(test, yes, &[], no, &[]);
            f.switch_to_block(yes);
            let one = f.iconst(I32, 1);
            f.return_(&[one]);
            f.switch_to_block(no);
            let zero = f.iconst(I32, 0);
            f.return_(&[zero]);
            assert!(matches!(
                Allocation::new(&f).unwrap().places[test],
                Place::Flags(_)
            ));
            for (x, result) in [0, 4, u64::MAX - 1].into_iter().zip(expected) {
                assert_eq!(run(&f, None, &mut [x]), result);
            }
            let ret = f.last_inst(yes).unwrap();
            f.insts[ret].args[0] = test;
            assert!(!matches!(
                Allocation::new(&f).unwrap().places[test],
                Place::Flags(_)
            ));
            assert_eq!(run(&f, None, &mut [4]), expected[1]);
        }
    }

    #[test]
    fn logical_masks_preserve_width_and_noncontiguous_fallback() {
        for ty in [I32, I64] {
            for mask in [0, 15, 0xff00, -4, -1, 0x5555, 0x7fff_ffff_0000_0000] {
                let (mut f, ptr) = method();
                let x = f.load(ty, Memory::Plain, ptr, 0);
                let y = f.band_imm(x, mask);
                let y = if ty == I32 { f.uextend(I64, y) } else { y };
                f.store(y, ptr, 0);
                let ok = f.iconst(I32, 0);
                f.return_(&[ok]);
                let input = 0xfedc_ba98_7654_321f;
                let mut data = [input];
                assert_eq!(run(&f, None, &mut data), 0);
                assert_eq!(
                    data[0],
                    input & mask as u64 & (u64::MAX >> (64 - ty.bits()))
                );
            }
        }
    }

    #[test]
    fn stack_arguments_and_live_caller_spills_survive_a_call() {
        let (mut f, ptr) = method();
        let mut kernel = Function::new();
        let start = kernel.create_block();
        kernel.switch_to_block(start);
        let mut args = vec![];
        let mut total = kernel.iconst(I64, 0);
        let mut values = [0u64; 32];
        for (i, v) in values.iter_mut().enumerate() {
            *v = (1 << 36) + i as u64 * 7;
            args.push(f.load(I64, Memory::Plain, ptr, (i * 8) as i32));
            kernel.params.push(I64);
            let param = kernel.append_block_param(start, I64);
            let scaled = kernel.imul_imm(param, i as i64 + 1);
            total = kernel.iadd(total, scaled);
        }
        let code = kernel.iconst(I32, 17);
        kernel.return_(&[total, code]);
        let call = f.call(Target::Kernel(0), &args, &[I64, I32]);
        let mut sum = f.first_result(call);
        for v in args {
            sum = f.iadd(sum, v);
        }
        f.store(sum, ptr, 0);
        f.return_(&[f.inst_results(call)[1]]);
        let expected = values
            .iter()
            .enumerate()
            .map(|(i, &n)| n * (i as u64 + 2))
            .sum::<u64>();
        assert_eq!(run(&f, Some(&kernel), &mut values), 17);
        assert_eq!(values[0], expected);
    }

    #[test]
    fn masked_store_preserves_adjacent_bytes_and_halfwords() {
        let (mut f, ptr) = method();
        let mask = f.load(I32, Memory::Plain, ptr, 8);
        let data = f.load(I32, Memory::Plain, ptr, 16);
        f.atomic_masked_store(ptr, mask, data);
        let result = f.atomic_load(I32, ptr);
        f.return_(&[result]);
        for bits in [8, 16] {
            for shift in (0..32).step_by(bits) {
                let mask = ((1u64 << bits) - 1) << shift;
                let data = 0x92ab_43ef & mask;
                let mut slots = [0x1234_5678_89ab_cdef, mask, data];
                let expected = (slots[0] & !mask) | data;
                assert_eq!(run(&f, None, &mut slots), expected as i32);
                assert_eq!(slots[0], expected);
            }
        }
    }

    #[test]
    fn atomic_compare_exchange_returns_the_old_word_on_both_paths() {
        let (mut f, ptr) = method();
        let old = f.iconst(I32, -1);
        let new = f.iconst(I32, 42);
        let seen = f.atomic_cas(ptr, old, new);
        f.return_(&[seen]);
        let mut slot = [0x1122_3344_ffff_ffffu64];
        assert_eq!(run(&f, None, &mut slot), -1);
        assert_eq!(run(&f, None, &mut slot), 42);
        assert_eq!(slot, [0x1122_3344_0000_002a]);
    }

    #[test]
    fn floats_stay_in_registers_and_overflow_to_the_normal_allocator() {
        let (mut f, ptr) = method();
        let xs: Vec<_> = (0..42)
            .map(|n| f.load(F64, Memory::Plain, ptr, n * 8))
            .collect();
        let mut sum = f.f64const(0.5);
        for &x in &xs {
            let square = f.fmul(x, x);
            sum = f.fadd(sum, square);
        }
        f.store(sum, ptr, 0);
        let ok = f.iconst(I32, 0);
        f.return_(&[ok]);
        let places = Allocation::new(&f).unwrap().places;
        assert!(matches!(places[sum], Place::Fp(_)));
        assert!(xs.iter().any(|&v| matches!(places[v], Place::Stack(_))));
        let mut slots: Vec<_> = (0..42).map(|n| (n as f64).to_bits()).collect();
        assert_eq!(run(&f, None, &mut slots), 0);
        assert_eq!(f64::from_bits(slots[0]), 23821.5);
    }

    #[test]
    fn float_abi_preserves_live_values_across_calls() {
        let mut kernel = Function::new();
        let entry = kernel.create_block();
        kernel.params.push(F64);
        kernel.switch_to_block(entry);
        let x = kernel.append_block_param(entry, F64);
        let squared = kernel.fmul(x, x);
        kernel.return_(&[squared]);

        let (mut f, ptr) = method();
        let arg = f.load(F64, Memory::Plain, ptr, 0);
        let saved = f.load(F64, Memory::Plain, ptr, 8);
        let call = f.call(Target::Kernel(0), &[arg], &[F64]);
        let diff = f.fsub(f.first_result(call), saved);
        f.store(diff, ptr, 0);
        let ok = f.iconst(I32, 0);
        f.return_(&[ok]);
        let places = Allocation::new(&f).unwrap().places;
        assert!(matches!(places[arg], Place::Fp(_)));
        assert!(!matches!(places[saved], Place::Fp(_)));
        let mut slots = [3.5f64.to_bits(), 1.25f64.to_bits()];
        assert_eq!(run(&f, Some(&kernel), &mut slots), 0);
        assert_eq!(f64::from_bits(slots[0]), 11.0);
    }

    #[test]
    fn float_to_long_saturates_and_nan_becomes_zero() {
        let (mut f, ptr) = method();
        let raw = f.load(I64, Memory::Plain, ptr, 0);
        let double = f.bitcast(F64, raw);
        let long = f.fcvt_to_sint_sat(I64, double);
        f.store(long, ptr, 0);
        let status = f.iconst(I32, 0);
        f.return_(&[status]);
        for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -25.75, 1.5] {
            let mut slots = [n.to_bits()];
            assert_eq!(run(&f, None, &mut slots), 0);
            assert_eq!(slots[0] as i64, n as i64);
        }
    }

    #[test]
    fn helper_arguments_cross_the_host_stack_boundary() {
        extern "C" fn combine(
            a: u64,
            b: u64,
            c: u64,
            d: u64,
            e: u64,
            f: u64,
            g: u64,
            h: u64,
            i: u64,
        ) -> u64 {
            [a, b, c, d, e, f, g, h, i]
                .into_iter()
                .fold(0, |v, n| v * 10 + n)
        }
        let (mut f, ptr) = method();
        let addr = f.iconst(I64, combine as *const () as usize as i64);
        let inputs: Vec<_> = (1..=9).map(|i| f.iconst(I64, i)).collect();
        let call = f.indirect(addr, &inputs, &[I64]);
        let value = f.first_result(call);
        f.store(value, ptr, 0);
        let ok = f.iconst(I32, 11);
        f.return_(&[ok]);
        let mut slots = [0];
        assert_eq!(run(&f, None, &mut slots), 11);
        assert_eq!(slots[0], 123456789);
    }

    #[test]
    fn signed_division_preserves_java_overflow() {
        let (mut f, ptr) = method();
        let a = f.load(I64, Memory::Plain, ptr, 0);
        let b = f.load(I64, Memory::Plain, ptr, 8);
        let q = f.sdiv(a, b);
        let r = f.srem(a, b);
        f.store(q, ptr, 0);
        f.store(r, ptr, 8);
        let ok = f.iconst(I32, 0);
        f.return_(&[ok]);
        for (a, b) in [(i64::MIN, -1), (-37, 5), (37, -5), (i64::MAX, 1)] {
            let mut data = [a as u64, b as u64];
            assert_eq!(run(&f, None, &mut data), 0);
            assert_eq!(data, [a.wrapping_div(b) as u64, a.wrapping_rem(b) as u64]);
        }
    }
}
