use super::*;
use crate::classfile::class::Class;
use crate::common::value::StackFrameValue;

#[test]
fn safepoint_map_ignores_null_numbers_and_unused_slots() {
    use Kind::*;
    let frame = SavedFrame {
        pc: 10,
        instruction_pc: 10,
        kinds: vec![Ref, Int, Long, Tail, Float, Double, Tail, Empty, Ref, Ref],
        callee: None,
    };
    assert_eq!(frame.references(&[8, 1, 2, 3, 4, 5, 6, 7, 0, 9]), [8, 9]);
}

#[test]
fn shared_code_table_reclaims_only_dead_entries_before_growth() {
    let mut map = HashMap::with_capacity(8);
    let capacity = map.capacity();
    let live = Arc::new(42);
    remember(&mut map, 0, &live);
    for key in 1..capacity {
        remember(&mut map, key, &Arc::new(0));
    }
    remember(&mut map, capacity, &live);
    assert_eq!(map.len(), 2);
    assert!(map.capacity() <= capacity);
    assert!(Arc::ptr_eq(&map[&0].upgrade().unwrap(), &live));
    assert_eq!(Arc::strong_count(&live), 1);
}

#[test]
fn jit_is_opt_in_and_threshold_must_be_positive() {
    let mut space = Metaspace::create();
    space.configure_jit(&[]).unwrap();
    assert!(space.jit.is_none());
    space
        .configure_jit(&["-Xint".into(), "-Xjit".into()])
        .unwrap();
    assert!(space.jit.is_none());
    assert!(space
        .configure_jit(&["-Xjit".into(), "-Xjit-threshold=0".into()])
        .is_err());
    assert!(space
        .configure_jit(&["-Xjit".into(), "-Xjit-cache-entries=0".into()])
        .is_err());
}

#[test]
fn startup_jit_honors_explicit_settings_and_interpreter_mode() {
    let mut space = Metaspace::create();
    space.configure_jit(&["-Xjit-startup".into()]).unwrap();
    assert_eq!(space.jit.as_ref().unwrap().capacity, 4096);
    space
        .configure_jit(&[
            "-Xjit-startup".into(),
            "-Xjit-cache-entries=12".into(),
            "-Xjit-threshold=5".into(),
        ])
        .unwrap();
    let jit = space.jit.as_ref().unwrap();
    assert_eq!((jit.capacity, jit.threshold), (12, 5));
    space
        .configure_jit(&["-Xint".into(), "-Xjit-startup".into()])
        .unwrap();
    assert!(space.jit.is_none());
}

#[test]
fn tiered_compiler_is_opt_in_and_shared_only_within_a_vm() {
    let mut space = Metaspace::create();
    space
        .configure_jit(&["-Xjit-tiered".into(), "-Xint".into()])
        .unwrap();
    assert!(space.jit.is_none());
    assert!(space.shared.code.worker.get().is_none());
    space.configure_jit(&["-Xjit-tiered".into()]).unwrap();
    let jit = space.jit.as_ref().unwrap();
    assert!(jit.tiered && !jit.sync);
    assert_eq!((jit.threshold, jit.upgrade), (320, 2560));
    assert!(space.shared.code.worker.get().unwrap().is_ok());
    let other = Metaspace::create();
    assert!(other.shared.code.worker.get().is_none());
}

#[test]
fn tiered_wide_local_runs_in_machine_code() {
    let mut space = Metaspace::create();
    space.classes.push(Class::new());
    let mut heap = Heap::with_limit(64);
    let mut frame = StackFrame::new(
        0,
        1,
        261,
        vec![0xc4, 0x84, 1, 4, 0xfc, 0x18, 0xc4, 0x15, 1, 4, 0xac],
        "wide".into(),
        "()I".into(),
        "Test".into(),
    );
    frame.local[260] = StackFrameValue::Int(1234);
    for startup in [true, false] {
        let backend = compiler::Backend::new(startup, true).unwrap();
        let code = compiler::compile(
            backend,
            &frame,
            &space.classes,
            &heap,
            frame.code.len(),
            false,
        )
        .unwrap();
        let mut slots = [0u64; SLOTS + 1];
        slots[260] = 1234;
        let mut context = Runtime::new(&mut heap, &space);
        // SAFETY: slots includes the wide local and code owns the live module.
        let id = unsafe { (code.entry)(slots.as_mut_ptr(), &mut heap, &mut context) };
        assert!(matches!(
            code.exits[id as usize],
            Exit::Return(10, 0xac, Some(Kind::Int))
        ));
        assert_eq!(slots[0], 234);
    }
}

#[test]
fn jit_stats_require_an_active_jit_and_positive_interval() {
    let mut space = Metaspace::create();
    space.configure_jit(&["-Xjit-stats".into()]).unwrap();
    assert!(!space.jit_stats_enabled());
    space.configure_jit(&["-Xjit".into()]).unwrap();
    assert!(!space.jit_stats_enabled());
    space
        .configure_jit(&["-Xjit".into(), "-Xjit-stats=5".into()])
        .unwrap();
    assert!(space.jit_stats_enabled());
    for interval in ["0", "-1", "abc", ""] {
        assert!(space
            .configure_jit(&["-Xjit".into(), format!("-Xjit-stats={interval}")])
            .is_err());
    }
}

#[test]
fn rejected_loop_skips_resampling_without_disabling_other_loops() {
    use crate::classfile::class::{CodeAttribute, MethodInfo};
    use crate::common::stack_frame::create_stack_frame;
    let mut space = Metaspace::create();
    space
        .configure_jit(&["-Xjit".into(), "-Xjit-threshold=1".into()])
        .unwrap();
    let mut heap = Heap::with_limit(64);
    let bytes = vec![
        0xb2, 0, 1, 0x00, 0x9a, 0xff, 0xfc, // getstatic, nop, ifne 0
        0x84, 0, 0xff, 0x1a, 0x9d, 0xff, 0xfc, 0xb1, // do { --i; } while (i > 0)
    ];
    let method = MethodInfo {
        body: crate::classfile::class::MethodBody {
            class_name: "Test".into(),
            method_name: "loops".into(),
            descriptor: "(I)V".into(),
            ..Default::default()
        }
        .into(),
        class_id: 0,
        method_id: 0,
        access_flag: crate::classfile::class::MethodAccessFlag::Static as u16,
        name_index: 0,
        descriptor_index: 0,
        attributes_count: 1,
        param: vec![crate::common::param::DataType::Int],
        attributes: vec![AttributeInfo::Code(CodeAttribute::new(
            1,
            1,
            bytes.len() as u32,
            bytes,
            0,
            vec![],
        ))],
    };
    let mut stack = vec![create_stack_frame(&method).unwrap()];
    let mut class = Class::new();
    class.method_info.push(method);
    space.classes.push(class);
    stack[0].local[0] = StackFrameValue::Int(100);
    run(&mut stack, &mut heap, &mut space, None).unwrap();
    let target = MethodIndex {
        class_id: 0,
        method_id: 0,
    };
    assert!(matches!(
        space.jit.as_ref().unwrap().method_state(target),
        Some(State::Interpreted)
    ));

    let mut profile = LoopProfile::new();
    stack[0].instruction_pc = 4;
    let site = (0..SAMPLE_INTERVAL)
        .find_map(|_| profile.sample(&stack[0], 0x9a))
        .unwrap();
    profile
        .execute(site, &mut stack, &mut heap, &mut space)
        .unwrap();
    // 后续采样跳过已经拒绝的位置。
    for _ in 0..SAMPLE_INTERVAL * 2 {
        assert!(profile.sample(&stack[0], 0x9a).is_none());
    }

    stack[0].pc = 7;
    stack[0].instruction_pc = 11;
    let site = (0..SAMPLE_INTERVAL)
        .find_map(|_| profile.sample(&stack[0], 0x9d))
        .unwrap();
    profile
        .execute(site, &mut stack, &mut heap, &mut space)
        .unwrap();
    assert_eq!(stack[0].pc, 14);
    assert!(matches!(stack[0].local[0], StackFrameValue::Int(0)));
}

#[test]
fn compiled_array_load_follows_compaction_and_rejects_invalid_ids() {
    let mut space = Metaspace::create();
    space.configure_jit(&["-Xjit".into()]).unwrap();
    let mut heap = Heap::with_limit(256);
    let dead = heap.create_basic_array(10, 3, 1).unwrap();
    let live = heap.create_basic_array(10, 1, 1).unwrap();
    heap.put_basic_array_element(live as u32, 0, 123);
    let mut frame = StackFrame::new(
        0,
        2,
        1,
        vec![0x2a, 0x03, 0x2e, 0xac],
        "first".into(),
        "([I)I".into(),
        "Test".into(),
    );
    frame.local[0] = StackFrameValue::Reference(live as u32);
    let code = compiler::compile(
        space.jit.as_ref().unwrap().backend,
        &frame,
        &{
            let mut c = crate::runtime::classes::Classes::default();
            c.push(Class::new());
            c
        },
        &heap,
        frame.code.len(),
        false,
    )
    .unwrap();
    // iaload 应当只用机器指令，不需要调用运行时函数。
    assert!(code._operations.is_empty());
    let run = |heap: &mut Heap, id: usize| {
        let mut slots = [0u64; SLOTS + 1];
        slots[0] = id as u64;
        let mut context = Runtime::new(heap, &space);
        // SAFETY: code 持有机器码，当前调用独占堆和临时槽。
        let exit = unsafe { (code.entry)(slots.as_mut_ptr(), heap, &mut context) };
        match &code.exits[exit as usize] {
            Exit::Return(..) => Some(slots[0]),
            Exit::Resume(frames, _) => {
                assert_eq!(frames[0].pc, 2);
                None
            }
        }
    };
    assert_eq!(run(&mut heap, live), Some(123));
    let old = heap.address(live);
    let marked = crate::memory::bitmap::Bitmap::new(heap.id_limit());
    marked.insert(live);
    let pins = crate::memory::bitmap::Bitmap::new(heap.id_limit());
    let moved = heap.compact(&marked, &pins, &heap.fields.lock().unwrap());
    let previous = live;
    let live = moved.get(live as u32) as usize;
    assert_eq!(live, dead);
    assert_ne!(heap.address(live), old);
    heap.put_basic_array_element(live as u32, 0, 456);
    assert_eq!(run(&mut heap, live), Some(456));
    for id in [0, previous, u32::MAX as usize] {
        assert_eq!(run(&mut heap, id), None);
    }
    let reused = heap.create_basic_array(5, 1, 1).unwrap();
    assert_eq!(heap.address(reused), 16);
    assert_eq!(run(&mut heap, reused), None);

    // 同一份机器码先遇到未分配的页，再从新发布的第二页读值。
    let page = crate::runtime::heap::PAGE_SIZE;
    let mut larger = Heap::with_limit(page * 32);
    assert_eq!(run(&mut larger, page), None);
    for _ in 1..page {
        larger.create_basic_array(8, 0, 1).unwrap();
    }
    let next = larger.create_basic_array(10, 1, 1).unwrap();
    assert_eq!(next, page);
    larger.put_basic_array_element(next as u32, 0, 789);
    assert_eq!(run(&mut larger, next), Some(789));
}

#[test]
fn invalid_or_unsupported_code_is_never_published() {
    let mut space = Metaspace::create();
    space.configure_jit(&["-Xjit".into()]).unwrap();
    let backend = space.jit.as_ref().unwrap().backend;
    let mut classes = crate::runtime::classes::Classes::default();
    classes.push(Class::new());
    let mut heap = Heap::with_limit(64);
    for code in [
        vec![0x10],                         // truncated bipush
        vec![0x60, 0xac],                   // stack underflow
        vec![0x1b, 0xac],                   // invalid local
        vec![0x03, 0x03, 0x60, 0xac],       // exceeds max_stack
        vec![0xa7, 0, 1, 0xac],             // jump into an instruction
        vec![0x03, 0x99, 0, 4, 0x04, 0xac], // inconsistent branch stacks
        // Both branches write local 0, but iload_0 cannot read a reference.
        vec![
            0x03, 0x99, 0, 8, 0x01, 0x4b, 0xa7, 0, 5, 0x03, 0x3b, 0x1a, 0xac,
        ],
        vec![0x03],             // no return
        vec![0xb2, 0, 1, 0xac], // getstatic
    ] {
        let frame = StackFrame::new(0, 1, 1, code, "calc".into(), "(I)I".into(), "Test".into());
        assert!(
            compiler::compile(backend, &frame, &classes, &heap, frame.code.len(), false).is_err()
        );
    }
    // A failed translation must leave the module usable.
    let mut frame = StackFrame::new(
        0,
        2,
        1,
        vec![0x1a, 0x04, 0x60, 0xac],
        "calc".into(),
        "(I)I".into(),
        "Test".into(),
    );
    frame.local[0] = StackFrameValue::Int(i32::MAX);
    let c = compiler::compile(backend, &frame, &classes, &heap, frame.code.len(), false).unwrap();
    let mut slots = [0u64; SLOTS + 1];
    slots[0] = i32::MAX as u64;
    // SAFETY: the module is live and the slot buffer matches the compiled signature.
    let mut context = Runtime::new(&mut heap, &space);
    let exit = unsafe { (c.entry)(slots.as_mut_ptr(), &mut heap, &mut context) };
    assert!(matches!(
        c.exits[exit as usize],
        Exit::Return(3, 0xac, Some(Kind::Int))
    ));
    assert_eq!(slots[0] as i32, i32::MIN);
}
