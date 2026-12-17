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
    let vm = runtime.lock().unwrap();
    assert_eq!(vm.heap.get_array_element(array, 0).1, Some(40));
    assert_eq!(vm.heap.get_array_element(array, 1).1, Some(41));
}

#[test]
fn stack_only_bytecode_can_finish_while_another_thread_holds_the_runtime() {
    let runtime = Vm::create().into_shared();
    let mut worker = JavaThread::new(Arc::clone(&runtime), 1);
    let (done, result) = mpsc::channel();
    let guard = runtime.lock().unwrap();
    let handle = thread::spawn(move || {
        // iconst_1, iconst_2, iadd, istore_0, return
        worker
            .run(entry(vec![0x04, 0x05, 0x60, 0x3b, 0xb1]))
            .unwrap();
        done.send(()).unwrap();
    });
    let finished = result.recv_timeout(Duration::from_secs(3));
    drop(guard);
    handle.join().unwrap();
    finished.expect("stack-only instructions waited for the runtime lock");
}
