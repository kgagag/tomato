//! 分配空间不足或调用 System.gc() 时发起 Full GC。回收期间 GC 线程独占堆，
//! 无需再申请分配线程已经持有的 Vm 锁。
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, RwLock, RwLockReadGuard,
    },
    thread,
};

use crate::{
    classfile::class::{Class, FieldAccessFlag},
    common::{stack_frame::StackFrame, value::StackFrameValue},
    runtime::{heap::Heap, threads::Threads},
};

#[derive(Default, Debug)]
pub(crate) struct World {
    pub gate: RwLock<()>,
    pub requested: AtomicBool,
    // 只有等待锁、I/O 或 GC 的线程把原栈移到这里，不复制栈帧。
    parked: Mutex<HashMap<thread::ThreadId, Vec<StackFrame>>>,
    pub threads: Arc<Threads>,
}

impl World {
    // 阻塞前移动整个 Vec，恢复执行前取回。整个过程不遍历栈帧。
    pub fn pause<'a, T>(
        &'a self,
        running: &mut Option<RwLockReadGuard<'a, ()>>,
        stack: &mut Vec<StackFrame>,
        wait: impl FnOnce() -> T,
    ) -> T {
        let id = thread::current().id();
        self.parked
            .lock()
            .unwrap()
            .insert(id, std::mem::take(stack));
        running.take();
        let result = wait();
        *running = Some(self.gate.read().unwrap());
        *stack = self.parked.lock().unwrap().remove(&id).unwrap();
        result
    }
}

#[derive(Default)]
pub(crate) struct Roots {
    pub world: Arc<World>,
    // 只记录实例引用字段的偏移量，包含继承的字段。
    pub fields: HashMap<u32, Vec<u32>>,
    pub callers: Vec<Vec<StackFrame>>,
    pub temporary: Vec<u32>,
    pub depth: usize,
    pub literals: HashSet<u32>,
    pub emergency: Option<u32>,
}

fn scan(stack: &[StackFrame], refs: &mut Vec<u32>) {
    for frame in stack {
        for slot in frame.local.iter().chain(&frame.op_stack) {
            if let StackFrameValue::Reference(id) = slot {
                refs.push(*id);
            }
        }
        refs.extend_from_slice(&frame.native_roots);
        if frame.throwable_id != 0 {
            refs.push(frame.throwable_id);
        }
    }
}

impl Roots {
    pub fn enter(&mut self) -> usize {
        let base = self.temporary.len();
        self.depth += 1;
        base
    }

    pub fn leave(&mut self, base: usize) {
        self.temporary.truncate(base);
        self.depth -= 1;
    }
}

// 仅在触发 GC 时调用。分配线程独占 Vm，可以直接读取当前栈和所有 Class。
pub(crate) fn scan_current(stack: &[StackFrame], classes: &[Class]) -> Vec<u32> {
    let mut refs = Vec::new();
    scan(stack, &mut refs);
    for class in classes {
        for field in class.field_info.values() {
            if FieldAccessFlag::Static.is_set(field.access_flag) {
                if let StackFrameValue::Reference(id) = field.value {
                    refs.push(id);
                }
            }
        }
    }
    refs
}

type Job = (Box<Heap>, Vec<u32>, mpsc::SyncSender<Box<Heap>>);

pub(crate) struct Collector {
    sender: Option<mpsc::SyncSender<Job>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Collector {
    pub fn start() -> std::io::Result<Self> {
        let (sender, jobs) = mpsc::sync_channel::<Job>(0);
        let worker = thread::Builder::new()
            .name("tomato-full-gc".into())
            .spawn(move || {
                while let Ok((mut heap, roots, reply)) = jobs.recv() {
                    let world = Arc::clone(&heap.roots.world);
                    {
                        world.requested.store(true, Ordering::Release);
                        let _stop = world.gate.write().expect("GC safepoint poisoned");
                        full_gc(&mut heap, roots);
                        world.requested.store(false, Ordering::Release);
                    }
                    if reply.send(heap).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
        })
    }

    pub fn collect(&self, heap: Heap, roots: Vec<u32>) -> Heap {
        let (reply, done) = mpsc::sync_channel(0);
        self.sender
            .as_ref()
            .unwrap()
            .send((Box::new(heap), roots, reply))
            .expect("GC thread exited");
        *done.recv().expect("GC thread failed")
    }
}

impl Drop for Collector {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn full_gc(heap: &mut Heap, mut roots: Vec<u32>) {
    let before = heap.used;
    let mut queue = VecDeque::new();
    let mut marked = vec![false; heap.address_map.len()];
    let enqueue = |id: u32, queue: &mut VecDeque<u32>, marked: &mut [bool]| {
        if id != 0 && !marked[id as usize] {
            marked[id as usize] = true;
            queue.push_back(id);
        }
    };

    heap.roots.world.threads.gc_roots(&mut roots);
    for stack in heap.roots.world.parked.lock().unwrap().values() {
        scan(stack, &mut roots);
    }
    for stack in &heap.roots.callers {
        scan(stack, &mut roots);
    }
    roots.extend(heap.roots.temporary.iter().copied());
    roots.extend(heap.roots.emergency);
    roots.extend(heap.class_pool.values().copied());
    roots.extend(heap.roots.literals.iter().copied());
    for root in roots {
        enqueue(root, &mut queue, &mut marked);
    }

    while let Some(id) = queue.pop_front() {
        if heap.is_array(id as usize) {
            let (_, atype, rank) = heap.get_array_info(id);
            if rank > 1 || atype == 12 {
                for i in 0..heap.get_array_length(id) as usize {
                    if let Some(child) = heap.get_reference_array_element(id, i) {
                        enqueue(child as u32, &mut queue, &mut marked);
                    }
                }
            }
        } else {
            for &offset in &heap.roots.fields[&heap.get_class(id)] {
                if let Some(child) = heap.get_field_ptr(id, offset) {
                    enqueue(child, &mut queue, &mut marked);
                }
            }
        }
    }
    heap.compact(&marked);
    heap.collections += 1;
    if heap.trace_gc {
        eprintln!(
            "[Full GC #{}] {} -> {} bytes, Xmx={}, live={}, thread={}",
            heap.collections,
            before,
            heap.used,
            heap.capacity(),
            heap.order.len(),
            thread::current().name().unwrap_or("unknown")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        classfile::class::ConstantPoolInfo as Cp,
        common::value::StackFrameValue::{Null, Reference},
        runtime::vm::{JavaThread, Vm},
    };
    use std::time::{Duration, Instant};

    fn frame() -> StackFrame {
        StackFrame::new(0, 2, 1, vec![], "run".into(), "()V".into(), "Worker".into())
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
        class.field_info.get_mut("root").unwrap().value = Reference(c);
        vm.metaspace.classes.push(class);
        heap.alloc(&stack, &vm.metaspace).collect().unwrap();
        assert_eq!(heap.order, [a, b, c]);

        stack[0].local[0] = Null;
        stack[1].op_stack.clear();
        vm.metaspace.classes[0]
            .field_info
            .get_mut("root")
            .unwrap()
            .value = Null;
        heap.alloc(&stack, &vm.metaspace).collect().unwrap();
        assert!(heap.order.is_empty());
    }

    #[test]
    fn vm_lock_waiter_keeps_its_operand_stack_until_it_resumes() {
        let mut vm = Vm::with_limit(64);
        let id = vm.heap.create_basic_array(10, 1, 1).unwrap() as u32;
        let world = vm.heap.roots.world.clone();
        let runtime = vm.into_shared();
        let mut worker = JavaThread::new(runtime.clone(), 1);
        let mut vm = runtime.lock().unwrap();
        let join = thread::spawn(move || {
            let mut entry = frame();
            std::sync::Arc::make_mut(&mut entry.body).code = vec![0xbe, 0x57, 0xb1]; // arraylength, pop, return
            entry.op_stack.push(Reference(id));
            worker.run(entry).unwrap();
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while world.parked.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        let Vm { heap, metaspace } = &mut *vm;
        heap.alloc(&[], metaspace).collect().unwrap();
        assert_eq!(heap.order, [id]);
        drop(vm);
        join.join().unwrap();
        assert!(world.parked.lock().unwrap().is_empty());
        let mut vm = runtime.lock().unwrap();
        let Vm { heap, metaspace } = &mut *vm;
        heap.alloc(&[], metaspace).collect().unwrap();
        assert!(heap.order.is_empty());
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
            class_name: "java/lang/Object".into(),
            method_name: "clone".into(),
            descriptor: "()Ljava/lang/Object;".into(),
            access_flag: MethodAccessFlag::Native as u16,
            method_id: 0,
            class_id: 0,
            name_index: 0,
            descriptor_index: 0,
            attributes_count: 0,
            param: vec![],
            attributes: vec![],
        };
        crate::native::native::run_native(&clone, &mut stack, &mut vm.heap, &mut vm.metaspace)
            .unwrap();
        let Reference(copy) = stack[0].op_stack[0] else {
            panic!("missing clone")
        };
        assert_eq!(vm.heap.collection_count(), 1);
        assert_ne!(copy, id);
        assert_eq!(vm.heap.get_array_element(copy, 0).1, Some(123));
        vm.heap.alloc(&stack, &vm.metaspace).collect().unwrap();
        assert_eq!(vm.heap.order, [copy]);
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
        assert_eq!(heap.address_map[live as usize], 0);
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
        assert_eq!(heap.order.len(), 1);
        assert_eq!(heap.free_bytes(), 24);
    }

    #[test]
    fn only_literals_keep_interned_strings_alive() {
        let mut heap = Heap::with_limit(48);
        let literal = heap.create_basic_array(5, 1, 1).unwrap() as u32;
        let dynamic = heap.create_basic_array(5, 1, 1).unwrap() as u32;
        heap.intern_string(vec![65], literal);
        heap.roots.literals.insert(literal);
        heap.intern_string(vec![66], dynamic);
        heap.create_basic_array(5, 1, 1).unwrap();
        assert_eq!(heap.get_constant_string_pool(&[65]), Some(literal));
        assert_eq!(heap.get_constant_string_pool(&[66]), None);
    }

    #[test]
    fn collector_waits_for_running_threads() {
        let mut heap = Heap::with_limit(16);
        let world = heap.roots.world.clone();
        let running = world.gate.read().unwrap();
        let (tx, rx) = mpsc::channel();
        let task = thread::spawn(move || {
            tx.send(()).unwrap();
            heap.create_basic_array(8, 8, 1).unwrap();
            tx.send(()).unwrap();
            heap.collection_count()
        });
        rx.recv().unwrap();
        let blocked = rx.recv_timeout(Duration::from_millis(100));
        drop(running);
        assert_eq!(blocked, Err(mpsc::RecvTimeoutError::Timeout));
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(task.join().unwrap(), 1);
    }
}
