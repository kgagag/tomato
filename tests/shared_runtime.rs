use std::{
    sync::{mpsc, Arc, Barrier},
    thread,
    time::Duration,
};
use tomato::{
    common::{
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Reference},
    },
    runtime::vm::{JavaThread, Vm},
};

fn entry(code: Vec<u8>) -> StackFrame {
    StackFrame::new(0, 3, 3, code, "run".into(), "()V".into(), "Worker".into())
}

#[test]
fn two_stacks_store_their_own_locals_into_one_java_array() {
    let mut vm = Vm::create();
    let array = vm.heap.create_basic_array(10, 2, 1).unwrap() as u32;
    let runtime = vm.into_shared();
    let start = Barrier::new(2);
    thread::scope(|scope| {
        for index in 0..2 {
            let start = &start;
            let mut worker = JavaThread::new(Arc::clone(&runtime), index + 1);
            scope.spawn(move || {
                // aload_0, iload_1, iload_2, iastore, return
                let mut frame = entry(vec![0x2a, 0x1b, 0x1c, 0x4f, 0xb1]);
                frame.local = vec![Reference(array), Int(index as i32), Int(40 + index as i32)];
                start.wait();
                worker.run(frame).unwrap();
            });
        }
    });
    let mut reader = JavaThread::new(runtime, 3);
    reader.inspect_heap(|heap| {
        assert_eq!(heap.get_array_element(array, 0).1, Some(40));
        assert_eq!(heap.get_array_element(array, 1).1, Some(41));
    });
}

#[test]
fn stack_only_bytecode_can_finish_while_another_thread_holds_the_class_registry() {
    // iconst_1, iconst_2, iadd, istore_0, return
    run_while_locked(Vm::create(), entry(vec![0x04, 0x05, 0x60, 0x3b, 0xb1]));
}

#[test]
fn repeated_numeric_ldc_w_can_finish_while_another_thread_holds_the_class_registry() {
    use tomato::classfile::class::{Class, ConstantPoolInfo};
    use tomato::interpreter::instructions::opcode_ldc::ldc;

    let mut vm = Vm::create();
    let mut class = Class::new();
    class.constant_pool = vec![ConstantPoolInfo::Integer(0); 258];
    class.constant_pool[257] = ConstantPoolInfo::Integer(100000);
    vm.metaspace.classes.push(class);
    // 首次 ldc_w #257 正常解析，再回到同一条指令，随后 istore_0, return。
    let mut stack = vec![entry(vec![0x13, 1, 1, 0x3b, 0xb1])];
    ldc(&mut stack, &mut vm.heap, &mut vm.metaspace).unwrap();
    let mut frame = stack.pop().unwrap();
    assert_eq!(frame.op_stack.pop(), Some(Int(100000)));
    frame.pc = 0;
    run_while_locked(vm, frame);
}

fn run_while_locked(vm: Vm, frame: StackFrame) {
    let runtime = vm.into_shared();
    let mut worker = JavaThread::new(Arc::clone(&runtime), 1);
    let (done, result) = mpsc::channel();
    let loader = JavaThread::new(runtime, 2);
    let guard = loader.metaspace().class_map.write().unwrap();
    let handle = thread::spawn(move || {
        worker.run(frame).unwrap();
        done.send(()).unwrap();
    });
    let finished = result.recv_timeout(Duration::from_secs(3));
    drop(guard);
    handle.join().unwrap();
    finished.expect("stack-only instructions waited for the class registry");
}

#[test]
fn array_access_can_finish_while_another_thread_registers_a_class() {
    let mut vm = Vm::create();
    let array = vm.heap.create_basic_array(10, 1, 1).unwrap() as u32;
    // aload_0, iconst_0, iconst_1, iastore, aload_0, iconst_0, iaload, pop, return
    let mut frame = entry(vec![0x2a, 0x03, 0x04, 0x4f, 0x2a, 0x03, 0x2e, 0x57, 0xb1]);
    frame.local[0] = Reference(array);
    run_while_locked(vm, frame);
}
