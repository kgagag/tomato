//! 两种 GC 共用根扫描和引用处理。只有 Full GC 与线程转储需要暂停全部线程。
mod full;
mod roots;
use full::*;
#[path = "concurrent_gc.rs"]
mod concurrent;
#[cfg(test)]
mod tests;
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
