//! Java 线程建立只含值和编号的 IR。每台 VM 共享一个后台编译线程。
//! 基础版在优化期间仍能执行，版本只在下一次进入机器码前替换。
use super::*;
use crate::common::stack_frame::create_stack_frame;
use std::{
    cell::Cell,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

const CODE_LIMIT: usize = 64 * 1024 * 1024;
pub(super) struct Lease {
    live: Arc<AtomicUsize>,
    bytes: usize,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.live.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

type Product = Result<Arc<Compiled>, CompileError>;
#[derive(Default)]
pub(super) struct Ticket {
    result: OnceLock<(Product, Duration)>,
    reported: AtomicBool,
}
pub(super) struct Tier {
    current: Arc<Ticket>,
    pending: Option<Arc<Ticket>>,
    waiting: Option<Arc<[Dependency]>>,
    count: Cell<u32>,
    threshold: u32,
    done: bool,
}

impl Tier {
    // 只读缓存中的本线程计数。仍在执行机器码时不能替换缓存入口。
    pub(super) fn hot(&self, weight: u32) -> bool {
        if self.done {
            return false;
        }
        if let Some(task) = &self.pending {
            return task.result.get().is_some();
        }
        self.count.set(self.count.get().saturating_add(weight));
        self.count.get() >= self.threshold
    }
}

struct Task {
    ir: compiler::Prepared,
    ticket: Arc<Ticket>,
    frontend: Duration,
}

impl Task {
    fn finish(self, live: &Arc<AtomicUsize>) {
        let start = Instant::now();
        let result = self
            .ir
            .finish()
            .map_err(CompileError::from)
            .and_then(|mut code| {
                let bytes = code.size;
                live.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    n.checked_add(bytes).filter(|&n| n <= CODE_LIMIT)
                })
                .map_err(|_| CompileError::CodeLimit)?;
                code.lease = Some(Lease {
                    live: live.clone(),
                    bytes,
                });
                Ok(Arc::new(code))
            });
        let _ = self
            .ticket
            .result
            .set((result, self.frontend + start.elapsed()));
    }
}

// OSR 只有入口槽类型一致才能共用同一份机器码。
#[derive(PartialEq, Eq, Hash)]
struct Key {
    site: Site,
    optimized: bool,
    input: Vec<Kind>,
}
pub(super) struct Worker {
    sender: Option<mpsc::SyncSender<Box<Task>>>,
    thread: Option<thread::JoinHandle<()>>,
    tasks: Mutex<HashMap<Key, Weak<Ticket>>>,
    live: Arc<AtomicUsize>,
}

impl fmt::Debug for Worker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Compiler")
            .field("live_bytes", &self.live)
            .finish()
    }
}

impl Worker {
    pub fn start() -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel::<Box<Task>>(64);
        let live = Arc::new(AtomicUsize::new(0));
        let usage = live.clone();
        let thread = thread::Builder::new()
            .name("tomato-jit".into())
            .spawn(move || {
                while let Ok(task) = rx.recv() {
                    task.finish(&usage);
                }
            })
            .map_err(|e| format!("JIT worker: {e}"))?;
        Ok(Self {
            sender: Some(tx),
            thread: Some(thread),
            tasks: Mutex::default(),
            live,
        })
    }

    fn request(
        &self,
        jit: &Jit,
        site: Site,
        optimized: bool,
        frame: &StackFrame,
        space: &Metaspace,
        heap: &Heap,
    ) -> Arc<Ticket> {
        let key = Key {
            site,
            optimized,
            input: frame
                .local
                .iter()
                .map(|v| Kind::of(*v).unwrap_or(Kind::Empty))
                .collect(),
        };
        let ticket = {
            let mut tasks = self.tasks.lock().unwrap();
            if let Some(ticket) = tasks.get(&key).and_then(Weak::upgrade) {
                if let Some(stats) = &jit.stats {
                    stats.lock().unwrap().shared += 1;
                }
                return ticket;
            }
            if tasks.len() >= 8192 {
                tasks.retain(|_, v| v.strong_count() > 0);
            }
            let ticket = Arc::new(Ticket::default());
            tasks.insert(key, Arc::downgrade(&ticket));
            ticket
        };
        let start = Instant::now();
        let end = match site {
            Site::Loop(l) => l.end,
            Site::Method(_) => frame.code.len(),
        };
        let mode = if optimized {
            compiler::Backend::new(false, true).map_err(|_| CompileError::Unsupported("backend"))
        } else {
            Ok(jit.backend)
        };
        let prepared = mode.and_then(|backend| {
            compiler::prepare(
                backend,
                frame,
                &space.classes,
                heap,
                end,
                matches!(site, Site::Loop(_)),
            )
        });
        match prepared {
            Err(reason) => {
                let _ = ticket.result.set((Err(reason), start.elapsed()));
            }
            Ok(ir) => {
                let task = Task {
                    ir,
                    ticket: ticket.clone(),
                    frontend: start.elapsed(),
                };
                if jit.sync {
                    task.finish(&self.live)
                } else if self
                    .sender
                    .as_ref()
                    .unwrap()
                    .try_send(Box::new(task))
                    .is_err()
                {
                    let _ = ticket
                        .result
                        .set((Err(CompileError::QueueFull), start.elapsed()));
                }
            }
        }
        if let Some(stats) = &jit.stats {
            stats.lock().unwrap().queued += 1;
        }
        ticket
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Ticket {
    fn read(&self, jit: &Jit, site: Site, space: &Metaspace) -> Option<Product> {
        let (result, time) = self.result.get()?;
        if let Some(stats) = &jit.stats {
            if !self.reported.swap(true, Ordering::Relaxed) {
                let mut stats = stats.lock().unwrap();
                stats.compilation(
                    site,
                    result.as_ref().err().map(CompileError::reason),
                    *time,
                    space,
                    jit.verbose,
                );
                if let Ok(code) = result {
                    stats.code_bytes += code.size;
                }
            }
        }
        Some(result.clone())
    }
}

fn worker(space: &Metaspace) -> &Worker {
    space.shared.code.worker.get().unwrap().as_ref().unwrap()
}

impl Jit {
    pub(super) fn baseline(
        &mut self,
        site: Site,
        frame: &StackFrame,
        space: &Metaspace,
        heap: &Heap,
    ) -> Option<usize> {
        if matches!(self.state_mut(site), State::Counting(_)) {
            let ticket = worker(space).request(self, site, false, frame, space, heap);
            *self.state_mut(site) = State::Queued(ticket);
        }
        let State::Queued(ticket) = self.state_mut(site) else {
            return None;
        };
        ticket.result.get()?;
        let current = ticket.clone();
        match current.read(self, site, space)? {
            Ok(code) => {
                let slot = self.install(site, code);
                self.cache[slot].tier = Some(Tier {
                    current,
                    pending: None,
                    waiting: None,
                    count: Cell::new(0),
                    threshold: self.upgrade,
                    done: false,
                });
                Some(slot)
            }
            Err(error) => {
                *self.state_mut(site) = error.next_state();
                None
            }
        }
    }

    pub(super) fn promote(&mut self, slot: usize, space: &Metaspace, heap: &Heap) {
        let entry = &mut self.cache[slot];
        let Some(tier) = entry.tier.as_mut() else {
            return;
        };
        let site = entry.site;
        if !tier.hot(1) {
            return;
        }
        if tier
            .waiting
            .as_ref()
            .is_some_and(|deps| !deps.iter().any(|d| d.ready(&space.classes, heap)))
        {
            tier.count.set(0);
            return;
        }
        tier.waiting = None;
        if tier.pending.is_none() {
            let Some(mut frame) = create_stack_frame(space.method_at(site.method())) else {
                return;
            };
            if let Site::Loop(l) = site {
                frame.pc = l.start;
            }
            for (v, &kind) in frame.local.iter_mut().zip(&entry.code.input) {
                *v = kind.unpack(0);
            }
            let ticket = worker(space).request(self, site, true, &frame, space, heap);
            self.cache[slot].tier.as_mut().unwrap().pending = Some(ticket);
        }
        let tier = self.cache[slot].tier.as_ref().unwrap();
        let Some(result) = tier.pending.as_ref().unwrap().read(self, site, space) else {
            return;
        };
        let entry = &mut self.cache[slot];
        let tier = entry.tier.as_mut().unwrap();
        let ticket = tier.pending.take().unwrap();
        tier.done = true;
        match result {
            Ok(code) if code.input == entry.code.input => {
                if self.verbose {
                    let m = space.method_at(site.method());
                    eprintln!(
                        "[jit] promoted {}.{}{} bytes={} -> {}",
                        m.class_name, m.method_name, m.descriptor, entry.code.size, code.size
                    );
                }
                entry.code = code;
                tier.current = ticket;
                if let Some(stats) = &self.stats {
                    stats.lock().unwrap().promoted += 1;
                }
            }
            Err(error) => {
                // 优化版暂时不可用时，仍保留正在使用的基础版。
                match error {
                    CompileError::Unsupported(_) => return,
                    CompileError::Waiting(deps) => tier.waiting = Some(deps),
                    CompileError::CodeLimit | CompileError::QueueFull => {}
                }
                tier.done = false;
                tier.count.set(0);
            }
            _ => {}
        }
    }
}
