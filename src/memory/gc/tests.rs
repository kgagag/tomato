use super::*;
use crate::{
    classfile::class::{Class, ConstantPoolInfo as Cp},
    common::value::StackFrameValue::{Null, Reference},
    runtime::vm::Vm,
};
use std::time::Duration;

fn frame() -> StackFrame {
    StackFrame::new(0, 2, 1, vec![], "run".into(), "()V".into(), "Worker".into())
}

#[test]
fn compiled_roots_replace_stale_locals_but_keep_callers_and_native_handles() {
    let mut roots = Roots::default();
    roots.temporary.push(1);
    let mut stack = [frame(), frame()];
    stack[0].local[0] = Reference(2);
    stack[1].local[0] = Reference(3);
    stack[1].op_stack.push(Reference(4));
    stack[1].native_roots.push(5);
    stack[1].throwable_id = 6;
    for direct in [false, true] {
        let mapped = CompiledFrame {
            refs: &[7],
            trace: 42,
            direct,
        };
        let mut refs = roots.snapshot(&stack, Some(mapped));
        refs.sort_unstable();
        if direct {
            assert_eq!(refs, [1, 2, 3, 4, 5, 6, 7]);
        } else {
            assert_eq!(refs, [1, 2, 5, 6, 7]);
        }
        roots.pause_with(&stack, Some(mapped), || {
            let state = roots.world.state.lock().unwrap();
            let parked = &state.parked[&thread::current().id()];
            assert_eq!(parked.trace[0], 42);
            assert_eq!(parked.trace.len(), stack.len() + usize::from(direct));
        });
    }
}

#[test]
fn collector_failure_stops_the_vm() {
    // 仅在测试子进程中破坏布局锁，实际走两种收集器的失败路径。
    const CHILD: &str = "TOMATO_TEST_BROKEN_GC";
    if let Ok(mode) = std::env::var(CHILD) {
        thread::spawn(|| {
            thread::sleep(Duration::from_secs(10));
            std::process::exit(2);
        });
        let mut vm = Vm::with_limit(4096);
        if mode == "concurrent" {
            vm.heap.enable_concurrent_gc().unwrap();
        }
        let fields = &vm.heap.fields;
        let _ = std::panic::catch_unwind(|| {
            let _lock = fields.lock().unwrap();
            panic!("test: invalid GC layout");
        });
        vm.heap.alloc(&[], &vm.metaspace).collect().unwrap();
        panic!("collection returned after failure");
    }

    for mode in ["concurrent", "full"] {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "memory::gc::tests::collector_failure_stops_the_vm",
                "--nocapture",
            ])
            .env(CHILD, mode)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&result.stderr);
        assert_eq!(result.status.code(), Some(1), "{log}");
        assert_eq!(log.matches("Tomato fatal error:").count(), 1, "{log}");
        assert!(
            log.contains(&format!("Tomato fatal error: tomato-{mode}-gc panicked")),
            "{log}"
        );
    }
}

#[test]
fn unwinding_a_parked_thread_restores_the_running_count() {
    let mut roots = Roots::default();
    let world = roots.world.clone();
    let worker = thread::spawn(move || {
        roots.start();
        roots.pause(&[], || panic!("I/O failed"));
    });
    assert!(worker.join().is_err());
    let state = world.state.lock().unwrap();
    assert!(state.parked.is_empty());
    assert_eq!(state.running, 0);
}

#[test]
fn reads_current_stack_and_static_fields_only_at_collection() {
    let mut vm = Vm::with_limit(128);
    let heap = &mut vm.heap;
    let a = heap.create_basic_array(10, 1, 1).unwrap() as u32;
    let b = heap.create_basic_array(10, 1, 1).unwrap() as u32;
    let c = heap.create_basic_array(10, 1, 1).unwrap() as u32;
    let mut stack = vec![frame(), frame()];
    stack[0].local[0] = Reference(a);
    stack[1].op_stack.push(Reference(b));

    let mut class = Class::new();
    let cp = [
        Cp::Integer(0),
        Cp::Utf8("root".into()),
        Cp::Utf8("[I".into()),
    ];
    let mut field = std::io::Cursor::new(vec![0, 8, 0, 1, 0, 2, 0, 0]);
    class.field_info =
        crate::classloader::class_loader::get_field(&cp, 1, &mut field, "Test").unwrap();
    // 直接写 Class，不通过 setter，也没有任何快照更新。
    *class.field_info.get("root").unwrap().value.lock().unwrap() = Reference(c);
    vm.metaspace.classes.push(class);
    heap.alloc(&stack, &vm.metaspace).collect().unwrap();
    assert_eq!(heap.live_ids(), [a, b, c]);

    stack[0].local[0] = Null;
    stack[1].op_stack.clear();
    *vm.metaspace.classes[0]
        .field_info
        .get("root")
        .unwrap()
        .value
        .lock()
        .unwrap() = Null;
    heap.alloc(&stack, &vm.metaspace).collect().unwrap();
    assert!(heap.live_ids().is_empty());
}

#[test]
fn parked_thread_keeps_its_operands_and_temporary_references() {
    let mut vm = Vm::with_limit(128);
    let a = vm.heap.create_basic_array(10, 1, 1).unwrap() as u32;
    let b = vm.heap.create_basic_array(10, 1, 1).unwrap() as u32;
    let mut worker = vm.heap.fork();
    let (tx, rx) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let join = thread::spawn(move || {
        worker.roots.start();
        let mut stack = vec![frame()];
        stack[0].op_stack.push(Reference(a));
        worker.roots.temporary.push(b);
        worker.roots.pause(&stack, || {
            tx.send(()).unwrap();
            wait.recv().unwrap();
        });
        worker.roots.finish();
    });
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    vm.heap.alloc(&[], &vm.metaspace).collect().unwrap();
    assert_eq!(vm.heap.live_ids(), [a, b]);
    resume.send(()).unwrap();
    join.join().unwrap();
    vm.heap.alloc(&[], &vm.metaspace).collect().unwrap();
    assert!(vm.heap.live_ids().is_empty());
}

#[test]
fn native_clone_keeps_popped_receiver_during_allocation() {
    use crate::classfile::class::{MethodAccessFlag, MethodInfo};
    let mut vm = Vm::with_limit(32);
    let id = vm.heap.create_basic_array(10, 1, 1).unwrap() as u32;
    vm.heap.put_array_element(id, 0, 123);
    let mut stack = vec![frame()];
    stack[0].op_stack.push(Reference(id));
    let clone = MethodInfo {
        body: crate::classfile::class::MethodBody {
            class_name: "java/lang/Object".into(),
            method_name: "clone".into(),
            descriptor: "()Ljava/lang/Object;".into(),
            ..Default::default()
        }
        .into(),
        access_flag: MethodAccessFlag::Native as u16,
        method_id: 0,
        class_id: 0,
        name_index: 0,
        descriptor_index: 0,
        attributes_count: 0,
        param: vec![],
        attributes: vec![],
    };
    crate::native::native::run_native(&clone, &mut stack, &mut vm.heap, &mut vm.metaspace).unwrap();
    let Reference(copy) = stack[0].op_stack[0] else {
        panic!("missing clone")
    };
    assert_eq!(vm.heap.collection_count(), 1);
    assert_ne!(copy, id);
    assert_eq!(vm.heap.get_array_element(copy, 0).1, Some(123));
    vm.heap.alloc(&stack, &vm.metaspace).collect().unwrap();
    assert_eq!(vm.heap.live_ids(), [copy]);
}

#[test]
fn exact_limit_marks_before_moving_and_reuses_cleared_space() {
    let mut heap = Heap::with_limit(48);
    let dead = heap.create_basic_array(10, 2, 1).unwrap() as u32;
    let live = heap.create_basic_array(10, 2, 1).unwrap() as u32;
    heap.put_array_element(live, 0, 42);
    heap.roots.temporary.push(live);
    assert_eq!(heap.collection_count(), 0);
    let last = heap.create_basic_array(10, 2, 1).unwrap() as u32;
    assert_eq!(heap.collection_count(), 1);
    // Rust 临时根仍在使用 live 的数值，压缩时保留它并复用前面的小洞。
    assert_eq!(heap.address(live as usize), 16);
    assert_eq!(heap.get_array_element(live, 0).1, Some(42));
    assert_eq!(heap.get_array_length(last), 2);
    assert_eq!(heap.free_bytes(), 16);
    heap.put_array_element(last, 1, 99);
    let reused = heap.create_basic_array(10, 2, 1).unwrap() as u32;
    assert_eq!(reused, dead);
    assert_ne!(reused, 0);
    assert_eq!(heap.get_array_element(reused, 1).1, Some(0));
    assert_eq!(heap.collection_count(), 2);
}

#[test]
fn cyclic_graph_is_reclaimed_after_last_root_is_removed() {
    let mut heap = Heap::with_limit(56);
    let a = heap.create_reference_array(0, 1, 1, 12).unwrap() as u32;
    let b = heap.create_reference_array(0, 1, 1, 12).unwrap() as u32;
    heap.put_array_element(a, 0, b.into());
    heap.put_array_element(b, 0, a.into());
    heap.roots.temporary.push(a);
    // 32 live bytes + 32 requested. Retry once, then fail without corrupting the heap.
    assert!(heap.create_basic_array(8, 24, 1).is_err());
    assert_eq!(heap.collection_count(), 1);
    assert_eq!(heap.get_array_element(b, 0).1, Some(a.into()));
    heap.roots.temporary.clear();
    heap.create_basic_array(8, 24, 1).unwrap();
    assert_eq!(heap.collection_count(), 2);
    assert_eq!(heap.live_ids().len(), 1);
    assert_eq!(heap.free_bytes(), 24);
}

#[test]
fn only_literals_keep_interned_strings_alive() {
    let mut heap = Heap::with_limit(48);
    let literal = heap.create_basic_array(5, 1, 1).unwrap() as u32;
    let dynamic = heap.create_basic_array(5, 1, 1).unwrap() as u32;
    heap.intern_string(vec![65], literal);
    heap.roots.world.literals.lock().unwrap().insert(literal);
    heap.intern_string(vec![66], dynamic);
    heap.create_basic_array(5, 1, 1).unwrap();
    assert_eq!(heap.get_constant_string_pool(&[65]), Some(literal));
    assert_eq!(heap.get_constant_string_pool(&[66]), None);
}

#[test]
fn collector_waits_for_running_threads() {
    let mut heap = Heap::with_limit(16);
    let mut other = heap.fork();
    other.roots.start();
    let (tx, rx) = mpsc::channel();
    let task = thread::spawn(move || {
        tx.send(()).unwrap();
        heap.create_basic_array(8, 8, 1).unwrap();
        tx.send(()).unwrap();
        heap.collection_count()
    });
    rx.recv().unwrap();
    let blocked = rx.recv_timeout(Duration::from_millis(100));
    other.roots.finish();
    assert_eq!(blocked, Err(mpsc::RecvTimeoutError::Timeout));
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(task.join().unwrap(), 1);
}
