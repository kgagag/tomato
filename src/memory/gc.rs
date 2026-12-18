//! 分配空间不足或调用 System.gc() 时发起 Full GC。回收期间 GC 线程独占堆，
//! 无需再申请分配线程已经持有的 Vm 锁。
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{mpsc, Arc, Mutex, RwLock, Weak},
    thread,
};

use crate::{
    common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue},
    runtime::{heap::Heap, threads::Threads},
};

#[derive(Default, Debug)]
pub(crate) struct World {
    pub gate: RwLock<()>,
    pub statics: Mutex<HashMap<(usize, u16), u32>>,
    pub threads: Weak<Threads>,
}

#[derive(Default)]
pub(crate) struct Roots {
    pub world: Arc<World>,
    // 只记录实例引用字段的偏移量，包含继承的字段。
    pub fields: HashMap<u32, Vec<u32>>,
    pub stacks: HashMap<u32, Vec<u32>>,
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
        if frame.throwable_id != 0 {
            refs.push(frame.throwable_id);
        }
    }
}

impl Roots {
    pub fn enter(&mut self, stack: &[StackFrame]) -> usize {
        let base = self.temporary.len();
        self.depth += 1;
        scan(stack, &mut self.temporary);
        base
    }

    pub fn leave(&mut self, base: usize) {
        self.temporary.truncate(base);
        self.depth -= 1;
    }

    // 纯栈指令只能移动、复制或丢弃已有引用，下一次访问共享数据前快照仍覆盖所有活引用。
    pub fn publish(
        &mut self,
        id: u32,
        stack: &[StackFrame],
        error: Option<&Throwable>,
        base: usize,
    ) {
        let refs = self.stacks.entry(id).or_default();
        refs.clear();
        scan(stack, refs);
        if stack.last().is_some_and(|f| f.pause.is_some()) {
            // Native 可能已弹出 I/O 缓冲区或 wait 的接收对象。
            refs.extend_from_slice(&self.temporary[base..]);
        }
        if let Some(Throwable::JavaObject(thrown)) = error {
            refs.push(*thrown);
        }
    }
}

type Job = (Box<Heap>, mpsc::SyncSender<Box<Heap>>);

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
                while let Ok((mut heap, reply)) = jobs.recv() {
                    let world = Arc::clone(&heap.roots.world);
                    {
                        let _stop = world.gate.write().expect("GC safepoint poisoned");
                        full_gc(&mut heap);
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

    pub fn collect(&self, heap: Heap) -> Heap {
        let (reply, done) = mpsc::sync_channel(0);
        self.sender
            .as_ref()
            .unwrap()
            .send((Box::new(heap), reply))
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

fn full_gc(heap: &mut Heap) {
    let before = heap.used;
    let mut queue = VecDeque::new();
    let mut marked = vec![false; heap.address_map.len()];
    let enqueue = |id: u32, queue: &mut VecDeque<u32>, marked: &mut [bool]| {
        if id != 0 && !marked[id as usize] {
            marked[id as usize] = true;
            queue.push_back(id);
        }
    };

    let mut roots = Vec::new();
    if let Some(threads) = heap.roots.world.threads.upgrade() {
        threads.gc_roots(&mut roots, &mut heap.roots.stacks);
    }
    roots.extend(heap.roots.world.statics.lock().unwrap().values().copied());
    roots.extend(heap.roots.stacks.values().flatten().copied());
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
    use std::time::Duration;

    #[test]
    fn exact_limit_marks_before_moving_and_reuses_cleared_space() {
        let mut heap = Heap::with_limit(48);
        let dead = heap.create_basic_array(10, 2, 1).unwrap() as u32;
        let live = heap.create_basic_array(10, 2, 1).unwrap() as u32;
        heap.put_array_element(live, 0, 42);
        heap.roots.stacks.insert(1, vec![live]);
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
        heap.roots.stacks.insert(1, vec![a]);
        // 32 live bytes + 32 requested. Retry once, then fail without corrupting the heap.
        assert!(heap.create_basic_array(8, 24, 1).is_err());
        assert_eq!(heap.collection_count(), 1);
        assert_eq!(heap.get_array_element(b, 0).1, Some(a.into()));
        heap.roots.stacks.clear();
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
