//! 非移动并发标记清除。握手只等每个线程回答一次，工作线程不互相等待。
use super::{heap_roots, trace, Classes, Heap, World};
use crate::memory::bitmap::Bitmap;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU32, AtomicUsize, Ordering::*},
        mpsc, Arc, Condvar, Mutex,
    },
    thread,
};

#[derive(Default, Debug)]
struct Queue {
    incoming: VecDeque<u32>,
    closed: bool,
}

// GC 线程使用自己的 BFS 队列。工作线程只在首次标记引用时向 incoming 提交。
#[derive(Debug)]
pub(crate) struct Marker {
    pub(crate) active: AtomicU32, // JIT 也用 32 位 acquire 读取。
    pub(crate) referent: std::sync::OnceLock<u32>,
    bits: Bitmap,
    queue: Mutex<Queue>,
}

impl Marker {
    fn new(ids: usize) -> Self {
        Self {
            active: AtomicU32::new(0),
            referent: Default::default(),
            bits: Bitmap::new(ids),
            queue: Mutex::default(),
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active.load(Acquire) != 0
    }

    fn live(&self, id: u32) -> bool {
        self.bits.contains(id as usize)
    }

    fn first(&self, id: u32) -> bool {
        if id == 0 || self.live(id) {
            return false;
        }
        self.bits.insert(id as usize)
    }

    // 发布前统一登记。此时引用只指向同批对象（如 String 和 char[]），后续写入走屏障。
    pub(crate) fn allocated(&self, first: u32, stride: u32, count: u32) {
        if self.is_active() {
            for i in 0..count {
                self.first(first + i * stride);
            }
        }
    }

    pub(crate) fn protect(&self, id: u32) {
        if id != 0 && self.is_active() && !self.live(id) {
            let mut q = self.queue.lock().unwrap();
            if !q.closed && self.first(id) {
                q.incoming.push_back(id);
            }
        }
    }

    // 弱引用升级成强引用必须与封闭标记队列互斥。封闭后不再交出白对象。
    pub(crate) fn weak_read(&self, read: impl FnOnce() -> Option<u32>) -> Option<u32> {
        if !self.is_active() {
            return read();
        }
        let mut q = self.queue.lock().unwrap();
        let id = read()?;
        if q.closed {
            return (!self.is_active() || self.live(id)).then_some(id);
        }
        if self.first(id) {
            q.incoming.push_back(id);
        }
        Some(id)
    }

    fn collect(&self, heap: &Heap, classes: &Classes, pressure: bool) {
        let world = &heap.roots.world;
        let before = heap.capacity() - heap.free_bytes();
        let end = heap.id_limit();
        self.bits.clear(end);
        self.queue.lock().unwrap().closed = false;
        self.active.store(1, Release);

        // 第一轮跨过未启用写屏障时已在执行的指令。第二轮才开始采样根。
        world.handshake(false);
        let snapshots = world.handshake(true);
        let mut roots = Vec::new();
        let (mut references, null_queue) = world.global_roots(Some(classes), &mut roots, None);
        heap_roots(heap, &mut roots);
        // 只保留布局快照，遍历对象时不能阻止其他线程加载类。
        let fields = heap.fields.lock().unwrap().clone();
        let mut todo = VecDeque::new();
        for id in roots.into_iter().chain(snapshots.into_iter().flatten()) {
            if self.first(id) {
                todo.push_back(id);
            }
        }
        loop {
            while let Some(id) = todo.pop_front() {
                trace(heap, id, &fields, references.as_mut(), pressure, |child| {
                    if self.first(child) {
                        todo.push_back(child);
                    }
                });
            }
            let mut q = self.queue.lock().unwrap();
            if q.incoming.is_empty() {
                q.closed = true;
                break;
            }
            std::mem::swap(&mut todo, &mut q.incoming);
        }
        if let Some(refs) = references {
            refs.process(heap, &fields, &self.bits, null_queue, pressure);
        }
        let freed = heap.sweep(end, &fields, |id| self.live(id));
        self.active.store(0, Release);
        if heap.trace_gc {
            eprintln!(
                "[Concurrent GC #{}] {} -> {} bytes, freed={}, Xmx={}, thread=tomato-concurrent-gc",
                heap.collection_count(),
                before,
                heap.capacity() - heap.free_bytes(),
                freed,
                heap.capacity()
            );
        }
    }
}

impl World {
    fn handshake(&self, snapshot: bool) -> Vec<Vec<u32>> {
        let mut state = self.state.lock().unwrap();
        state.waiting = state.active.clone();
        // 正在阻塞的线程可能随时醒来，必须在允许它移除登记之前取得根。
        if snapshot {
            state.snapshots = state.parked.values().map(|p| p.refs.clone()).collect();
        }
        self.handshake.fetch_add(1, Release);
        while !state.waiting.is_empty() {
            state = self.changed.wait(state).unwrap();
        }
        std::mem::take(&mut state.snapshots)
    }
}

const WORKER: &str = "tomato-concurrent-gc";
type Job = (Heap, Classes, bool);

#[derive(Debug, Default)]
struct Progress {
    started: usize,
    completed: usize,
    last_pressure: usize,
}

#[derive(Debug)]
pub(crate) struct Concurrent {
    pub marker: Arc<Marker>,
    jobs: mpsc::Sender<Job>,
    threshold: AtomicUsize,
    cycle: Mutex<Progress>,
    done: Condvar,
}

impl Concurrent {
    pub fn start(heap: &Heap) -> std::io::Result<Self> {
        let (jobs, receiver) = mpsc::channel::<Job>();
        thread::Builder::new().name(WORKER.into()).spawn(move || {
            while let Ok((heap, classes, pressure)) = receiver.recv() {
                super::run_gc(WORKER, || {
                    let gc = heap.concurrent().unwrap();
                    gc.marker.collect(&heap, &classes, pressure);
                    let mut cycle = gc.cycle.lock().unwrap();
                    let free = heap.free_bytes();
                    let used = heap.capacity() - free;
                    let threshold = heap.capacity() * 7 / 10;
                    // 活对象本身就超过 70% 时避免每次补充分配区都唤醒 GC。
                    gc.threshold.store(
                        if used < threshold {
                            threshold
                        } else {
                            used + free / 4
                        },
                        Release,
                    );
                    cycle.completed = cycle.started;
                    if pressure {
                        cycle.last_pressure = cycle.completed;
                    }
                    gc.done.notify_all();
                });
            }
        })?;
        Ok(Self {
            marker: Arc::new(Marker::new(heap.reference_limit())),
            jobs,
            threshold: AtomicUsize::new(heap.capacity() * 7 / 10),
            cycle: Mutex::default(),
            done: Condvar::new(),
        })
    }

    fn submit(&self, cycle: &mut Progress, heap: &Heap, classes: &Classes, pressure: bool) {
        self.threshold.store(usize::MAX, Release);
        cycle.started += 1;
        self.jobs
            .send((heap.fork(), classes.share(), pressure))
            .unwrap_or_else(|_| super::fatal_gc(WORKER, "disconnected"));
    }

    pub fn trigger(&self, heap: &Heap, classes: &Classes, used: usize) {
        if !heap.roots.active || used < self.threshold.load(Acquire) {
            return;
        }
        let mut cycle = self.cycle.lock().unwrap();
        if cycle.started == cycle.completed && used >= self.threshold.load(Acquire) {
            self.submit(&mut cycle, heap, classes, false);
        }
    }

    // 显式请求需要一轮新的回收。空间不足时，已有预留块即可返回，否则必须完成压力回收。
    pub fn wait(&self, heap: &Heap, classes: &Classes, pressure: bool) {
        let mut cycle = self.cycle.lock().unwrap();
        let target = cycle.started + 1;
        loop {
            if pressure {
                if heap.has_reservation() || cycle.last_pressure >= target {
                    return;
                }
            } else if cycle.completed >= target {
                return;
            }
            if cycle.completed == cycle.started {
                self.submit(&mut cycle, heap, classes, pressure);
            }
            cycle = self.done.wait(cycle).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::vm::Vm;
    use std::time::{Duration, Instant};

    fn wait_for_round(world: &World, round: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while world.handshake.load(Acquire) < round {
            assert!(!world.requested.load(Acquire), "unexpected STW request");
            assert!(Instant::now() < deadline, "handshake timed out");
            thread::yield_now();
        }
    }

    #[test]
    fn new_objects_are_marked_together_without_scanning_uninitialized_fields() {
        let marker = Marker::new(65536);
        marker.allocated(61, 2, 8);
        assert!(!marker.live(61));
        marker.active.store(1, Release);
        marker.allocated(16, 0, 1);
        marker.allocated(61, 4, 2);
        marker.allocated(32760, 8, 8);
        for id in 0..65536 {
            let expected =
                matches!(id, 16 | 61 | 65) || (32760..32824).contains(&id) && id % 8 == 0;
            assert_eq!(marker.live(id), expected, "id={id}");
        }
        assert!(marker.queue.lock().unwrap().incoming.is_empty());
    }

    #[test]
    fn a_slow_thread_delays_collection_but_does_not_park_other_mutators() {
        let mut vm = Vm::with_limit(4096);
        vm.heap.enable_concurrent_gc().unwrap();
        let heap = &mut vm.heap;
        let world = heap.roots.world.clone();
        // 主线程故意不响应第二轮。另一个线程已提交自己的根，仍要能分配、写入和退出。
        heap.roots.start();
        let mut other = heap.fork();
        let (tx, rx) = mpsc::channel();
        let writer = thread::spawn(move || {
            other.roots.start();
            tx.send(0).unwrap();
            wait_for_round(&other.roots.world, 1);
            other.roots.poll(&[]);
            wait_for_round(&other.roots.world, 2);
            other.roots.poll(&[]);
            let id = other.create_basic_array(10, 3, 1).unwrap() as u32;
            other.put_array_element(id, 0, 42);
            other.roots.finish();
            tx.send(id).unwrap();
        });
        assert_eq!(rx.recv().unwrap(), 0);
        let mut request = heap.fork();
        let space = vm.metaspace;
        let gc = thread::spawn(move || request.alloc(&[], &space).collect().unwrap());
        wait_for_round(&world, 1);
        heap.roots.poll(&[]);
        wait_for_round(&world, 2);
        let id = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        writer.join().unwrap();
        assert_eq!(heap.collection_count(), 0);
        assert!(!world.requested.load(Acquire));
        assert_eq!(heap.get_array_element(id, 0).1, Some(42));
        heap.roots.poll(&[]);
        heap.roots.finish();
        gc.join().unwrap();
        assert_eq!(heap.collection_count(), 1);
        assert_eq!(heap.live_ids(), [id]);
    }

    #[test]
    fn sweep_reuses_dead_blocks_without_moving_survivors() {
        let mut vm = Vm::with_limit(256);
        vm.heap.enable_concurrent_gc().unwrap();
        let heap = &mut vm.heap;
        let dead = heap.create_reference_array(0, 1, 1, 12).unwrap() as u32;
        heap.put_reference_array_element(dead, 0, dead.into());
        let live = heap.create_basic_array(11, 1, 1).unwrap() as u32;
        let location = heap.address(live as usize);
        heap.put_array_element(live, 0, 123);
        heap.roots.temporary.push(live);
        heap.alloc(&[], &vm.metaspace).collect().unwrap();
        assert_eq!(heap.live_ids(), [live]);
        assert_eq!(heap.address(live as usize), location);
        assert_eq!(heap.get_array_element(live, 0).1, Some(123));
        let reused = heap.create_basic_array(11, 1, 1).unwrap() as u32;
        assert_eq!(reused, dead);
        assert_eq!(heap.address(reused as usize), 0);
        assert_eq!(heap.get_array_element(reused, 0).1, Some(0));
        heap.roots.temporary.clear();
        heap.alloc(&[], &vm.metaspace).collect().unwrap();
        assert_eq!(heap.free_bytes(), 256);
    }

    #[test]
    fn two_holes_satisfy_a_larger_request_without_moving_live_objects() {
        let mut vm = Vm::with_limit(128);
        vm.heap.enable_concurrent_gc().unwrap();
        let heap = &mut vm.heap;
        // 四个 32 字节对象，保留第二、第四个。48 字节跨两段分配。
        for i in 0..4 {
            let id = heap.create_basic_array(8, 24, 1).unwrap() as u32;
            if i % 2 == 1 {
                heap.roots.temporary.push(id);
                heap.put_array_element(id, 0, 77);
            }
        }
        let split = heap
            .alloc(&[], &vm.metaspace)
            .basic_array(8, 40, 1)
            .unwrap() as u32;
        assert_eq!(heap.free_bytes(), 16);
        assert_eq!(heap.collection_count(), 1);
        assert_eq!(heap.roots.world.handshake.load(Acquire), 2);
        assert_eq!(heap.address(heap.roots.temporary[0] as usize), 32);
        for i in 0..40 {
            heap.put_array_element(split, i, i as u64);
        }
        for i in 0..40 {
            assert_eq!(heap.get_array_element(split, i).1, Some(i as u64));
        }
        for id in &heap.roots.temporary {
            assert_eq!(heap.get_array_element(*id, 0).1, Some(77));
        }
        heap.roots.temporary.push(split);
        assert!(heap
            .alloc(&[], &vm.metaspace)
            .basic_array(8, 16, 1)
            .is_err());
        heap.roots.temporary.clear();
        let large = heap
            .alloc(&[], &vm.metaspace)
            .basic_array(8, 120, 1)
            .unwrap();
        assert_eq!(heap.address(large), 0);
        assert_eq!(heap.live_ids(), [large as u32]);
        assert_eq!(heap.get_array_element(large as u32, 39).1, Some(0));
    }

    #[test]
    fn eight_byte_holes_support_arrays_cas_and_transitive_liveness() {
        let mut vm = Vm::with_limit(512);
        vm.heap.enable_concurrent_gc().unwrap();
        let heap = &mut vm.heap;
        for i in 0..64 {
            let id = heap.create_basic_array(8, 0, 1).unwrap();
            if i % 2 == 0 {
                heap.roots.temporary.push(id as u32);
            }
        }
        heap.alloc(&[], &vm.metaspace).collect().unwrap();
        assert_eq!(heap.free_bytes(), 256);
        let values = heap.create_basic_array(11, 9, 1).unwrap() as u32;
        let chars = heap.create_basic_array(5, 20, 1).unwrap() as u32;
        let refs = heap.create_reference_array(7, 29, 1, 12).unwrap() as u32;
        assert_eq!(heap.free_bytes(), 0);
        assert_eq!(heap.get_array_info(refs), (Some(7), 12, 1));
        heap.put_array_element(values, 3, u64::MAX);
        heap.copy_array(values, 1, values, 4, 5);
        assert!(heap.compare_exchange(values, 8 + 6 * 8, 8, u64::MAX, 456));
        heap.put_array_element(chars, 17, 0x4e2d);
        heap.put_array_element(refs, 1, values.into());
        heap.put_array_element(refs, 2, chars.into());
        heap.copy_array(refs, 0, refs, 1, 27);
        heap.roots.temporary.clear();
        heap.roots.temporary.push(refs);
        heap.alloc(&[], &vm.metaspace).collect().unwrap();
        assert_eq!(heap.live_ids().len(), 3);
        assert_eq!(heap.get_array_element(refs, 2).1, Some(values.into()));
        assert_eq!(heap.get_array_element(refs, 3).1, Some(chars.into()));
        assert_eq!(heap.get_array_element(values, 6).1, Some(456));
        assert_eq!(heap.char_array(chars).unwrap().get(17), Some(0x4e2d));
        heap.roots.temporary.clear();
        heap.alloc(&[], &vm.metaspace).collect().unwrap();
        assert_eq!(heap.free_bytes(), 512);
        let all = heap.create_basic_array(8, 504, 1).unwrap();
        assert_eq!(heap.address(all), 0);
    }

    #[test]
    fn only_reference_targets_use_the_weak_read_barrier() {
        use crate::classfile::class::Class;

        let mut vm = Vm::with_limit(1024);
        let heap = &mut vm.heap;
        heap.enable_concurrent_gc().unwrap();
        let mut class = Class::new();
        class.instance_size = 8;
        class.class_name = "Plain".into();
        let plain = heap.create_object(&class).unwrap() as u32;
        class.id = 1;
        class.class_name = "java/lang/ref/WeakReference".into();
        heap.register_class(&class);
        class.super_class_name = class.class_name.clone();
        class.super_class_id = class.id;
        class.id = 2;
        class.class_name = "Child".into();
        let weak = heap.create_object(&class).unwrap() as u32;
        let value = heap.create_basic_array(8, 1, 1).unwrap() as u32;
        heap.put_field_reference(plain, 0, value);
        heap.put_field_reference(weak, 0, value);
        heap.put_field_reference(weak, 4, value);

        // 模拟标记刚结束、尚未清空弱引用的窗口。
        let marker = &heap.concurrent().unwrap().marker;
        marker.referent.set(0).unwrap();
        marker.active.store(1, Release);
        marker.queue.lock().unwrap().closed = true;
        assert_eq!(heap.get_field_ptr(plain, 0), Some(value));
        assert_eq!(heap.get_field_ptr(weak, 4), Some(value));
        assert_eq!(heap.get_field_ptr(weak, 0), None);
    }

    #[test]
    fn overwritten_edges_and_weak_upgrades_reach_the_marker_before_close() {
        let mut vm = Vm::with_limit(512);
        vm.heap.enable_concurrent_gc().unwrap();
        let heap = &mut vm.heap;
        let obj = heap.create_reference_array(0, 2, 1, 12).unwrap() as u32;
        let old = heap.create_basic_array(8, 1, 1).unwrap() as u32;
        let new = heap.create_basic_array(8, 1, 1).unwrap() as u32;
        let weak = heap.create_basic_array(8, 1, 1).unwrap() as u32;
        heap.put_reference_array_element(obj, 0, old.into());
        let m = &heap.concurrent().unwrap().marker;
        m.active.store(1, Release);
        heap.put_reference_array_element(obj, 0, new.into());
        assert_eq!(m.weak_read(|| Some(weak)), Some(weak));
        assert!(m.live(old) && m.live(new) && m.live(weak));
        let mut queue = m.queue.lock().unwrap();
        assert_eq!(queue.incoming.len(), 3);
        queue.closed = true;
        drop(queue);
        assert_eq!(m.weak_read(|| Some(obj)), None);
        assert_eq!(m.weak_read(|| Some(weak)), Some(weak));
    }
}
