use super::*;

#[test]
fn byte_array_reads_are_unaligned_and_bounded() {
    let mut heap = Heap::with_limit(128);
    let id = heap.create_basic_array(8, 9, 1).unwrap() as u32;
    for i in 0..9 {
        heap.put_basic_array_element(id, i, i as u64);
    }
    let base = u64::from(ARRAY_HEADER_SIZE);
    assert_eq!(bytes::<4>(&heap, Some(id), base + 1).unwrap(), [1, 2, 3, 4]);
    assert_eq!(
        bytes::<8>(&heap, Some(id), base + 1).unwrap(),
        [1, 2, 3, 4, 5, 6, 7, 8]
    );
    assert!(bytes::<4>(&heap, Some(id), base - 1).is_err());
    assert!(bytes::<8>(&heap, Some(id), base + 2).is_err());
    let chars = heap.create_basic_array(5, 2, 1).unwrap() as u32;
    heap.put_basic_array_element(chars, 0, 0x4e2d);
    heap.put_basic_array_element(chars, 1, 0x6587);
    let expected = [0x4e2du16.to_ne_bytes(), 0x6587u16.to_ne_bytes()].concat();
    assert_eq!(
        bytes::<4>(&heap, Some(chars), base).unwrap().as_slice(),
        expected
    );
    assert!(bytes::<4>(&heap, Some(chars), base + 1).is_err());
    put_bytes(&heap, chars, base + 1, &[5, 9]).unwrap();
    assert!(put_bytes(&heap, chars, base + 2, &[1, 2, 3, 4]).is_err());
    assert_eq!(
        bytes::<4>(&heap, Some(chars), base).unwrap(),
        [expected[0], 5, 9, expected[3]]
    );
}

#[test]
fn compiled_reference_read_distinguishes_null_from_invalid_access() {
    let mut heap = Heap::with_limit(256);
    let id = heap.create_reference_array(0, 2, 1, 12).unwrap() as u32;
    let bytes = heap.create_basic_array(8, 16, 1).unwrap() as u32;
    let base = u64::from(ARRAY_HEADER_SIZE);
    heap.put_reference_array_element(id, 1, bytes.into());
    assert_eq!(read_array_reference(&heap, id, base), Some(0));
    assert_eq!(
        read_array_reference(&heap, id, base + 4),
        Some(bytes.into())
    );
    for offset in [
        base - 1,
        base + 1,
        base + 8,
        u64::MAX,
        base | u64::from(STATIC),
    ] {
        assert_eq!(read_array_reference(&heap, id, offset), None);
    }
    assert_eq!(read_array_reference(&heap, 0, base), None);
    assert_eq!(read_array_reference(&heap, bytes, base), None);
}

#[test]
fn array_offsets_must_match_element_type_and_bounds() {
    let mut heap = Heap::with_limit(256);
    let id = heap.create_basic_array(11, 2, 1).unwrap() as u32;
    let base = u64::from(ARRAY_HEADER_SIZE);
    assert!(matches!(
        array_slot(&heap, id, base + 8, "getLongVolatile"),
        Some(Slot::Primitive(1))
    ));
    for offset in [base - 1, base + 1, base + 16] {
        assert!(array_slot(&heap, id, offset, "getLongVolatile").is_none());
    }
    assert!(array_slot(&heap, id, base, "putObject").is_none());
    assert!(array_slot(&heap, id, base, "compareAndSwapInt").is_none());
}

#[test]
fn selector_int_access_stays_in_the_allocated_buffer() {
    let mut heap = Heap::with_limit(16);
    heap.buffers.lock().unwrap().insert(8, vec![0; 12]);
    let mut frame = StackFrame::new(0, 4, 0, vec![], String::new(), String::new(), String::new());
    frame.op_stack = vec![Reference(1), Long(16), Int(-42)];
    memory(&mut frame, &mut heap, "putInt").unwrap();
    frame.op_stack = vec![Reference(1), Long(16)];
    memory(&mut frame, &mut heap, "getInt").unwrap();
    assert_eq!(frame.pop_int().unwrap(), -42);
    frame.op_stack = vec![Reference(1), Long(17), Int(0)];
    assert!(memory(&mut frame, &mut heap, "putInt").is_err());
    frame.op_stack = vec![Reference(1), Long(17)];
    assert!(memory(&mut frame, &mut heap, "getInt").is_err());
}

#[test]
fn rejected_copy_preserves_target_and_reference_slots() {
    let mut heap = Heap::with_limit(256);
    let dst = heap.create_basic_array(10, 1, 1).unwrap() as u32;
    let refs = heap.create_reference_array(0, 1, 1, 12).unwrap() as u32;
    let base = i64::from(ARRAY_HEADER_SIZE);
    let reference_base = i64::from(ARRAY_HEADER_SIZE);
    heap.put_basic_array_element(dst, 0, 1234);
    heap.put_reference_array_element(refs, 0, dst.into());
    let mut frame = StackFrame::new(0, 8, 0, vec![], String::new(), String::new(), String::new());
    for (src, from, target, to) in [
        (dst, base + 1, dst, base),
        (dst, base, dst, base + 1),
        (refs, reference_base, dst, base),
        (dst, base, refs, reference_base),
    ] {
        frame.op_stack = vec![
            Reference(1),
            Reference(src),
            Long(from),
            Reference(target),
            Long(to),
            Long(4),
        ];
        assert!(copy_memory(&mut frame, &mut heap, "copyMemory").is_err());
        assert_eq!(heap.get_basic_array_element(dst, 0).1, Some(1234));
        assert_eq!(heap.get_reference_array_element(refs, 0), Some(dst.into()));
    }
}

#[test]
fn failed_reallocation_preserves_the_original_block() {
    let mut heap = Heap::with_limit(16);
    let mut frame = StackFrame::new(0, 4, 0, vec![], String::new(), String::new(), String::new());
    frame.op_stack = vec![Reference(1), Long(0), Long(8)];
    memory(&mut frame, &mut heap, "reallocateMemory").unwrap();
    let base = frame.pop_long().unwrap();
    frame.op_stack = vec![Reference(1), Long(base), Long(-42)];
    memory(&mut frame, &mut heap, "putLong").unwrap();
    frame.op_stack = vec![Reference(1), Long(base), Long(17)];
    assert!(memory(&mut frame, &mut heap, "reallocateMemory").is_err());
    frame.op_stack = vec![Reference(1), Long(base)];
    memory(&mut frame, &mut heap, "getLong").unwrap();
    assert_eq!(frame.pop_long().unwrap(), -42);
    frame.op_stack = vec![Reference(1), Long(base), Long(16)];
    memory(&mut frame, &mut heap, "reallocateMemory").unwrap();
    assert_eq!(
        heap.buffers.lock().unwrap().values().next().unwrap().len(),
        16
    );
}

#[test]
fn native_buffers_reject_overflow_and_access_after_free() {
    let mut heap = Heap::with_limit(16);
    let mut frame = StackFrame::new(0, 4, 0, vec![], String::new(), String::new(), String::new());
    frame.op_stack = vec![Reference(1), Long(8)];
    memory(&mut frame, &mut heap, "allocateMemory").unwrap();
    let Some(Long(base)) = frame.op_stack.pop() else {
        panic!()
    };
    frame.op_stack = vec![Reference(1), Long(9)];
    assert!(memory(&mut frame, &mut heap, "allocateMemory").is_err());
    frame.op_stack = vec![Reference(1), Long(base + 1), Long(1)];
    assert!(memory(&mut frame, &mut heap, "putLong").is_err());
    frame.op_stack = vec![Reference(1), Long(base + 8)];
    assert!(memory(&mut frame, &mut heap, "getByte").is_err());
    frame.op_stack = vec![Reference(1), Long(base)];
    memory(&mut frame, &mut heap, "freeMemory").unwrap();
    frame.op_stack = vec![Reference(1), Long(base)];
    assert!(memory(&mut frame, &mut heap, "getByte").is_err());
}
