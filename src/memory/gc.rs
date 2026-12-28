//! 两种 GC 共用根扫描和引用处理。只有 Full GC 与线程转储需要暂停全部线程。
#[path = "concurrent_gc.rs"]
mod concurrent;
use super::bitmap::Bitmap;
use crate::{
    classfile::class::{Class, FieldAccessFlag},
    common::{stack_frame::StackFrame, value::StackFrameValue},
    runtime::{classes::Classes, heap::Heap, threads::Threads},
};
pub(crate) use concurrent::{Concurrent, Marker};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    thread,
};

#[derive(Clone, Copy, Default)]
pub(crate) enum ReferenceKind {
    #[default]
    Strong,
    Soft,
    Weak,
    Final,
    Phantom,
}

#[derive(Clone, Default)]
pub(crate) struct GcFields {
    pub bytes: u32,
    pub offsets: Vec<u32>,
    pub kind: ReferenceKind,
}

fn static_reference(class: &Class, name: &str) -> Option<u32> {
    match *class.field_info.get(name)?.value.lock().unwrap() {
        StackFrameValue::Reference(id) => Some(id),
        _ => None,
    }
}

// 只用 Reference 自己声明的字段。子类可能有同名字段，例如 Cleaner.next。
struct References<'a> {
    class: &'a Class,
    lock: u32,
    referent: u32,
    weak: Vec<u32>,
    finalizers: Vec<u32>,
    phantoms: Vec<u32>,
}

impl<'a> References<'a> {
    fn new(class: &'a Class) -> Option<Self> {
        Some(Self {
            class,
            lock: static_reference(class, "lock")?,
            referent: class.declared_referent()?,
            weak: Vec::new(),
            finalizers: Vec::new(),
            phantoms: Vec::new(),
        })
    }

    // 共用 ReferenceHandler 的 pending 链。Reference.next 非空表示已提交，
    // 与 Finalizer 管理未终结对象的同名 next 字段是两个不同的槽。
    fn process(
        mut self,
        heap: &Heap,
        layouts: &HashMap<u32, GcFields>,
        marked: &Bitmap,
        null_queue: Option<u32>,
        clear_soft: bool,
    ) -> usize {
        let fields = &self.class.field_info;
        let mut head = 0;
        let mut enqueue = |id| {
            let queue = heap.raw_reference(id, fields["queue"].offset);
            if queue.is_some()
                && queue != null_queue
                && heap.cas_reference(id, fields["next"].offset, 0, id)
            {
                heap.put_field_reference(id, fields["discovered"].offset, head);
                head = id;
            }
        };
        let referent = self.referent;
        let clear = |id| {
            let Some(target) = heap.raw_reference(id, referent) else {
                return false;
            };
            !marked.contains(target as usize) && heap.cas_reference(id, referent, target, 0)
        };

        // 先清弱引用。终结方法可以复活对象，不能让旧弱引用跟着复活。
        for id in self.weak.drain(..) {
            if clear(id) {
                enqueue(id);
            }
        }

        // 只标记终结目标，暂不遍历子对象，避免相互引用的两个目标互相遮蔽。
        // 保留 referent，直到 JDK Finalizer 调用完 finalize 并自行 clear。
        let mut todo = VecDeque::new();
        for id in self.finalizers.drain(..) {
            if let Some(target) = heap.raw_reference(id, referent) {
                if marked.insert(target as usize) {
                    enqueue(id);
                    todo.push_back(target);
                }
            }
        }
        let mut retained = 0;
        while let Some(id) = todo.pop_front() {
            retained += 1;
            trace(heap, id, layouts, Some(&mut self), clear_soft, |child| {
                if marked.insert(child as usize) {
                    todo.push_back(child);
                }
            });
        }
        // 新发现的弱引用和虚引用要等保活图确定后再处理。
        for id in self.weak.into_iter().chain(self.phantoms) {
            if clear(id) {
                enqueue(id);
            }
        }
        if head != 0 {
            heap.roots.world.threads.pending_references(
                self.lock,
                fields["pending"].value.clone(),
                head,
            );
        }
        retained
    }
}

#[derive(Debug)]
struct Parked {
    thread: u32,
    refs: Vec<u32>,
    fixed: Option<Vec<u32>>,
    trace: Vec<u64>,
}

#[derive(Default, Debug)]
struct State {
    running: usize,
    active: HashSet<thread::ThreadId>,
    waiting: HashSet<thread::ThreadId>,
    snapshots: Vec<Vec<u32>>,
    parked: HashMap<thread::ThreadId, Parked>,
}

#[derive(Default, Debug)]
pub(crate) struct World {
    state: Mutex<State>,
    changed: Condvar,
    pub requested: AtomicBool,
    handshake: AtomicUsize,
    pub(crate) concurrent: std::sync::OnceLock<Concurrent>,
    pub threads: Arc<Threads>,
    pub literals: Mutex<HashSet<u32>>,
    pub emergency: std::sync::OnceLock<u32>,
}

impl World {
    fn resume(&self, active: bool) -> Option<Parked> {
        let mut state = self.state.lock().unwrap();
        while self.requested.load(Ordering::Acquire) {
            state = self.changed.wait(state).unwrap();
        }
        let parked = state.parked.remove(&thread::current().id());
        state.running += usize::from(active);
        if active && self.concurrent.get().is_some() {
            state.active.insert(thread::current().id());
        }
        parked
    }

    // GC 和 Thread.dumpThreads 共享安全点，一次只允许一个请求暂停所有线程。
    fn with_parked<T>(&self, action: impl FnOnce(&mut State) -> T) -> T {
        let mut state = self.state.lock().unwrap();
        while self.requested.load(Ordering::Acquire) {
            state = self.changed.wait(state).unwrap();
        }
        self.requested.store(true, Ordering::Release);
        while state.running != 0 {
            state = self.changed.wait(state).unwrap();
        }
        let result = action(&mut state);
        self.requested.store(false, Ordering::Release);
        self.changed.notify_all();
        result
    }

    fn global_roots<'a>(
        &self,
        classes: Option<&'a Classes>,
        refs: &mut Vec<u32>,
        mut statics: Option<&mut Vec<Arc<crate::classfile::static_value::StaticValue>>>,
    ) -> (Option<References<'a>>, Option<u32>) {
        // 等待中的线程可能把暂存的引用链交给 Reference.pending，先读线程根。
        self.threads.gc_roots(refs);
        let mut references = None;
        let mut null_queue = None;
        if let Some(classes) = classes {
            for class in classes.iter() {
                refs.extend(class.protection_domain);
                match class.class_name.as_str() {
                    "java/lang/ref/Reference" => references = References::new(class),
                    "java/lang/ref/ReferenceQueue" => null_queue = static_reference(class, "NULL"),
                    _ => {}
                }
                for field in class.field_info.values() {
                    if FieldAccessFlag::Static.is_set(field.access_flag) {
                        // Reference.pending 可能在后面的引用处理阶段由 null 变成链头。
                        if let Some(slots) = statics.as_deref_mut() {
                            if matches!(
                                field.data_type,
                                crate::common::param::DataType::Reference(_)
                                    | crate::common::param::DataType::Array { .. }
                            ) {
                                slots.push(field.value.clone());
                            }
                        } else if let StackFrameValue::Reference(id) = *field.value.lock().unwrap()
                        {
                            refs.push(id);
                        }
                    }
                }
            }
        }
        (references, null_queue)
    }

    fn stop(&self, heap: &Heap, classes: Option<&Classes>, clear_soft: bool) {
        self.with_parked(|state| {
            let mut refs = Vec::new();
            let mut statics = Vec::new();
            let (references, null_queue) =
                self.global_roots(classes, &mut refs, Some(&mut statics));
            heap_roots(heap, &mut refs);
            // 类镜像、加载器、活线程与监视器还被 VM 用作稳定键。
            let pins = Bitmap::new(heap.id_limit());
            if let Some(r) = &references {
                pins.insert(r.lock as usize);
            }
            for &id in &refs {
                pins.insert(id as usize);
            }
            for parked in state.parked.values() {
                for &id in parked.fixed.as_ref().unwrap_or(&parked.refs) {
                    pins.insert(id as usize);
                }
                refs.extend_from_slice(&parked.refs);
            }
            for slot in &statics {
                if let StackFrameValue::Reference(id) = *slot.lock().unwrap() {
                    refs.push(id);
                }
            }
            let moved = full_gc(heap, refs, &pins, references, null_queue, clear_soft);
            if moved.is_empty() {
                return;
            }
            for parked in state.parked.values_mut() {
                if parked.fixed.is_some() {
                    for id in &mut parked.refs {
                        *id = moved.get(*id);
                    }
                }
            }
            for slot in statics {
                let mut value = slot.lock().unwrap();
                if let StackFrameValue::Reference(id) = *value {
                    *value = StackFrameValue::Reference(moved.get(id));
                }
            }
        });
    }
}

#[derive(Default)]
pub(crate) struct Roots {
    pub world: Arc<World>,
    pub callers: Vec<Vec<StackFrame>>,
    pub temporary: Vec<u32>,
    pub depth: usize,
    active: bool,
    seen: std::cell::Cell<usize>,
}

// JIT 在安全点已经把寄存器写回临时槽。普通入口替换栈顶的旧局部变量，
// 直接调用则多出一帧，调用者自己的引用和调用位置仍要保留。
#[derive(Clone, Copy)]
pub(crate) struct CompiledFrame<'a> {
    pub refs: &'a [u32],
    pub trace: u64,
    pub direct: bool,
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
    pub fn fork(&self) -> Self {
        Self {
            world: self.world.clone(),
            callers: Vec::new(),
            temporary: Vec::new(),
            depth: 0,
            active: false,
            seen: Default::default(),
        }
    }

    pub fn start(&mut self) {
        assert!(!self.active);
        self.world.resume(true);
        self.active = true;
    }

    pub fn finish(&mut self) {
        if self.active {
            let mut state = self.world.state.lock().unwrap();
            let id = thread::current().id();
            state.active.remove(&id);
            state.waiting.remove(&id);
            state.running -= 1;
            self.active = false;
            self.world.changed.notify_all();
        }
    }

    pub(crate) fn thread_traces(&self, stack: &[StackFrame], ids: &[u32]) -> Vec<Option<Vec<u64>>> {
        self.pause(stack, || {
            self.world.with_parked(|state| {
                ids.iter()
                    .map(|id| {
                        state
                            .parked
                            .values()
                            .find(|p| p.thread == *id)
                            .map(|p| p.trace.clone())
                    })
                    .collect()
            })
        })
    }

    fn snapshot(&self, mut stack: &[StackFrame], compiled: Option<CompiledFrame>) -> Vec<u32> {
        let mut refs = self.temporary.clone();
        if let Some(frame) = compiled {
            if !frame.direct {
                let (top, callers) = stack.split_last().unwrap();
                stack = callers;
                refs.extend_from_slice(&top.native_roots);
                if top.throwable_id != 0 {
                    refs.push(top.throwable_id);
                }
            }
            refs.extend_from_slice(frame.refs);
        }
        scan(stack, &mut refs);
        for caller in &self.callers {
            scan(caller, &mut refs);
        }
        refs
    }

    pub(crate) fn needs_poll(&self) -> bool {
        self.world.requested.load(Ordering::Acquire)
            || self.world.handshake.load(Ordering::Acquire) != self.seen.get()
    }

    // 在指令之间暂停时，只有当前线程能写自己的帧。让 GC 改写快照，
    // 等所有搬迁完成后，由原线程把结果写回。Native 和阻塞调用始终固定引用。
    pub(crate) fn poll_slots(
        &self,
        stack: &mut [StackFrame],
        compiled: Option<CompiledFrame>,
    ) -> HashMap<u32, u32> {
        if !self.world.requested.load(Ordering::Acquire) || self.world.concurrent.get().is_some() {
            self.poll_with(stack, compiled);
            return HashMap::new();
        }
        self.pause_slots(stack, compiled, || ()).1
    }

    pub(crate) fn pause_slots<T>(
        &self,
        stack: &mut [StackFrame],
        compiled: Option<CompiledFrame>,
        wait: impl FnOnce() -> T,
    ) -> (T, HashMap<u32, u32>) {
        let old = self.snapshot(stack, compiled);
        let mut fixed = self.temporary.clone();
        for f in stack.iter() {
            fixed.extend_from_slice(&f.native_roots);
            fixed.push(f.throwable_id);
        }
        for caller in &self.callers {
            scan(caller, &mut fixed);
        }
        let (result, updated) = self.park(stack, compiled, Some(fixed), wait);
        let moved: HashMap<_, _> = old
            .into_iter()
            .zip(updated)
            .filter(|(a, b)| a != b)
            .collect();
        if !moved.is_empty() {
            let len = stack.len() - usize::from(compiled.is_some_and(|c| !c.direct));
            for frame in &mut stack[..len] {
                for slot in frame.local.iter_mut().chain(&mut frame.op_stack) {
                    if let StackFrameValue::Reference(id) = slot {
                        if let Some(&new) = moved.get(id) {
                            *id = new;
                        }
                    }
                }
            }
        }
        (result, moved)
    }

    #[cfg(test)]
    pub(crate) fn poll(&self, stack: &[StackFrame]) {
        self.poll_with(stack, None);
    }

    // 只在解释器栈已还原或机器码已提交引用映射时响应。
    pub(crate) fn poll_with(&self, stack: &[StackFrame], compiled: Option<CompiledFrame>) {
        if self.world.requested.load(Ordering::Acquire) {
            self.pause_with(stack, compiled, || ());
        }
        let epoch = self.world.handshake.load(Ordering::Acquire);
        if epoch == self.seen.get() {
            return;
        }
        let refs = if epoch.is_multiple_of(2) {
            self.snapshot(stack, compiled)
        } else {
            Vec::new()
        };
        let mut state = self.world.state.lock().unwrap();
        if self.world.handshake.load(Ordering::Relaxed) == epoch
            && state.waiting.remove(&thread::current().id())
        {
            state.snapshots.push(refs);
            self.world.changed.notify_all();
        }
        self.seen.set(epoch);
    }

    pub fn pause<T>(&self, stack: &[StackFrame], wait: impl FnOnce() -> T) -> T {
        self.pause_with(stack, None, wait)
    }

    fn pause_with<T>(
        &self,
        stack: &[StackFrame],
        compiled: Option<CompiledFrame>,
        wait: impl FnOnce() -> T,
    ) -> T {
        self.park(stack, compiled, None, wait).0
    }

    fn park<T>(
        &self,
        stack: &[StackFrame],
        compiled: Option<CompiledFrame>,
        fixed: Option<Vec<u32>>,
        wait: impl FnOnce() -> T,
    ) -> (T, Vec<u32>) {
        let refs = self.snapshot(stack, compiled);
        // 已经阻塞的线程不能再响应采样请求，只保留每帧的类、方法和调用位置。
        let thread = stack.last().map_or(0, |f| f.thread_object);
        let skip = usize::from(compiled.is_some_and(|f| !f.direct));
        let trace = compiled
            .map(|f| f.trace)
            .into_iter()
            .chain(
                stack
                    .iter()
                    .rev()
                    .skip(skip)
                    .chain(self.callers.iter().rev().flat_map(|s| s.iter().rev()))
                    .map(|f| {
                        ((f.class as u64) << 32)
                            | ((f.method_id as u64) << 16)
                            | f.instruction_pc as u16 as u64
                    }),
            )
            .collect();
        {
            let mut state = self.world.state.lock().unwrap();
            let id = thread::current().id();
            state.active.remove(&id);
            if state.waiting.remove(&id)
                && self
                    .world
                    .handshake
                    .load(Ordering::Relaxed)
                    .is_multiple_of(2)
            {
                state.snapshots.push(refs.clone());
            }
            state.parked.insert(
                thread::current().id(),
                Parked {
                    thread,
                    refs,
                    fixed,
                    trace,
                },
            );
            state.running -= usize::from(self.active);
            self.world.changed.notify_all();
        }
        // 即使宿主 I/O 发生 panic，也要先恢复计数，避免 Roots::drop 重复扣减。
        struct Resume<'a>(&'a Roots, &'a mut Vec<u32>);
        impl Drop for Resume<'_> {
            fn drop(&mut self) {
                *self.1 = self.0.world.resume(self.0.active).unwrap().refs;
            }
        }
        let mut refs = Vec::new();
        let resume = Resume(self, &mut refs);
        let result = wait();
        drop(resume);
        (result, refs)
    }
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
impl Drop for Roots {
    fn drop(&mut self) {
        self.finish();
    }
}

const WORKER: &str = "tomato-full-gc";
type Job = (Box<Heap>, Option<Classes>, bool, mpsc::SyncSender<()>);

// 标记、清扫或搬移中断后，堆可能只更新了一部分。此时不能再分配 Java 异常或换收集器。
fn fatal_gc(name: &str, reason: &str) -> ! {
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr(),
        "Tomato fatal error: {name} {reason}. Heap state is unknown."
    );
    std::process::exit(1)
}

fn run_gc(name: &str, work: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
        fatal_gc(name, "panicked");
    }
}

pub(crate) struct Collector {
    sender: Option<mpsc::SyncSender<Job>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Collector {
    pub fn start() -> std::io::Result<Self> {
        let (sender, jobs) = mpsc::sync_channel::<Job>(0);
        let worker = thread::Builder::new().name(WORKER.into()).spawn(move || {
            while let Ok((heap, classes, clear_soft, reply)) = jobs.recv() {
                // reply 留在捕获范围外。出错时由 GC 报告原因，等待线程不会抢先收到断连。
                run_gc(WORKER, || {
                    heap.roots.world.stop(&heap, classes.as_ref(), clear_soft);
                    drop(classes);
                    drop(heap);
                });
                if reply.send(()).is_err() {
                    break;
                }
            }
        })?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
        })
    }
    pub fn collect(&self, heap: Heap, classes: Option<Classes>, clear_soft: bool) {
        let (reply, done) = mpsc::sync_channel(0);
        self.sender
            .as_ref()
            .unwrap()
            .send((Box::new(heap), classes, clear_soft, reply))
            .unwrap_or_else(|_| fatal_gc(WORKER, "disconnected"));
        done.recv()
            .unwrap_or_else(|_| fatal_gc(WORKER, "stopped before completing collection"));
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

fn heap_roots(heap: &Heap, roots: &mut Vec<u32>) {
    roots.extend(heap.roots.world.emergency.get().copied());
    // 在支持类卸载前，类镜像及发起过解析的加载器都保活。
    for (&loader, mirrors) in heap.class_pool.lock().unwrap().iter() {
        if let crate::classloader::loader::Loader::User(id) = loader {
            roots.push(id);
        }
        roots.extend(mirrors.values().copied());
    }
    roots.extend(heap.roots.world.literals.lock().unwrap().iter().copied());
}

fn trace(
    heap: &Heap,
    id: u32,
    fields: &HashMap<u32, GcFields>,
    references: Option<&mut References<'_>>,
    clear_soft: bool,
    mut visit: impl FnMut(u32),
) {
    if let Some(class) = heap.trace_array_or_class(id, &mut visit) {
        let layout = &fields[&class];
        let mut skip = None;
        if let Some(refs) = references {
            let pending = match layout.kind {
                ReferenceKind::Weak => Some(&mut refs.weak),
                ReferenceKind::Soft if clear_soft => Some(&mut refs.weak),
                ReferenceKind::Phantom => Some(&mut refs.phantoms),
                // 已入队的终结目标在回调结束前按强引用追踪，哪怕此时又触发 GC。
                ReferenceKind::Final
                    if heap
                        .raw_reference(id, refs.class.field_info["next"].offset)
                        .is_none() =>
                {
                    Some(&mut refs.finalizers)
                }
                _ => None,
            };
            if let Some(list) = pending {
                skip = Some(refs.referent);
                list.push(id);
            }
        }
        for &offset in &layout.offsets {
            if Some(offset) == skip {
                continue;
            }
            if let Some(child) = heap.raw_reference(id, offset) {
                visit(child);
            }
        }
    }
}

fn full_gc(
    heap: &Heap,
    roots: Vec<u32>,
    pins: &Bitmap,
    mut references: Option<References<'_>>,
    null_queue: Option<u32>,
    clear_soft: bool,
) -> crate::runtime::heap::Forwarding {
    let before = heap.capacity() - heap.free_bytes();
    let mut queue = VecDeque::new();
    let mut marked = Bitmap::new(heap.id_limit());
    let mut live = 0;
    let mut enqueue = |id: u32, queue: &mut VecDeque<u32>| {
        if id != 0 && marked.insert_exclusive(id as usize) {
            live += 1;
            queue.push_back(id);
        }
    };
    let fields = heap.fields.lock().unwrap();
    for root in roots {
        enqueue(root, &mut queue);
    }

    while let Some(id) = queue.pop_front() {
        trace(
            heap,
            id,
            &fields,
            references.as_mut(),
            clear_soft,
            |child| enqueue(child, &mut queue),
        );
    }
    if let Some(refs) = references {
        live += refs.process(heap, &fields, &marked, null_queue, clear_soft);
    }
    drop(queue);
    // 引用处理可能刚在监视器表挂上新的一批 pending 链。
    let mut pending = Vec::new();
    heap.roots.world.threads.gc_roots(&mut pending);
    for id in pending {
        pins.insert(id as usize);
    }
    let moved = heap.compact(&marked, pins, &fields);
    if heap.trace_gc {
        eprintln!(
            "[Full GC #{}] {} -> {} bytes, Xmx={}, live={}, thread={}",
            heap.collection_count(),
            before,
            heap.capacity() - heap.free_bytes(),
            heap.capacity(),
            live,
            thread::current().name().unwrap_or("unknown")
        );
    }
    moved
}

#[cfg(test)]
mod tests {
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
        crate::native::native::run_native(&clone, &mut stack, &mut vm.heap, &mut vm.metaspace)
            .unwrap();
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
}
