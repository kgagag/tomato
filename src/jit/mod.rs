//! 方法级 JIT。执行上下文和计数属于当前线程，已发布的机器码可由多个线程复用。
mod execute;
pub(crate) use execute::{invoke, run};
mod backend;
mod calls;
mod compiler;
mod concat;
mod continuation;
pub(crate) mod intrinsics;
mod ir;
pub(crate) use continuation::ReturnAddress;
mod decode;
pub(crate) mod profile;
mod runtime;
mod slots;
mod stats;
mod tiered;
use runtime::{Operation, Runtime};
use slots::{Kind, SLOTS};
use stats::Stats;

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex, Weak},
};

use crate::{
    classfile::class::{AttributeInfo, MethodIndex},
    common::{
        error::Throwable,
        stack_frame::{push_stack_frame, StackFrame, MAX_STACK_FRAMES},
    },
    interpreter::instructions::{
        opcode_return,
        opcode_thread::{MethodGuard, MethodLock},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

const SAMPLE_INTERVAL: u8 = 32;
const MAX_INLINE_DEPTH: usize = 6;
const MAX_SELF_INLINE: usize = 2;
// 直接调用只跨有限层机器码。更深的调用从 Java 栈继续，避免耗尽宿主栈。
const MAX_LINKS: usize = 20;
const LOOP_BUDGET: i64 = 4096;

type Entry = unsafe extern "C" fn(*mut u64, *mut Heap, *mut Runtime<'_>) -> i32;

// 退出点的槽位映射。GC 只读 Ref，去优化按同一份类型表还原 Java 值。
struct SavedFrame {
    pc: usize,
    instruction_pc: usize,
    kinds: Vec<Kind>,
    callee: Option<MethodIndex>,
}

impl SavedFrame {
    fn references(&self, slots: &[u64]) -> Vec<u32> {
        self.kinds
            .iter()
            .zip(slots)
            .filter_map(|(&k, &raw)| (k == Kind::Ref && raw != 0).then_some(raw as u32))
            .collect()
    }

    fn poll(
        &self,
        heap: &Heap,
        stack: &mut [StackFrame],
        method: MethodIndex,
        direct: bool,
        slots: &mut [u64],
    ) {
        let refs = self.references(slots);
        let trace = (u64::from(method.class_id) << 32)
            | (u64::from(method.method_id) << 16)
            | self.instruction_pc as u16 as u64;
        let moved = heap.roots.poll_slots(
            stack,
            Some(crate::memory::gc::CompiledFrame {
                refs: &refs,
                trace,
                direct,
            }),
        );
        if !moved.is_empty() {
            for (kind, slot) in self.kinds.iter().zip(slots) {
                if *kind == Kind::Ref {
                    if let Some(&new) = moved.get(&(*slot as u32)) {
                        *slot = u64::from(new);
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
enum ResumeKind {
    Guard,
    LoopArray,
    Unsupported,
    LoopEnd,
    Poll(Option<u32>),
}

enum Exit {
    Resume(Vec<SavedFrame>, ResumeKind),
    Return(usize, u8, Option<Kind>),
}

struct Compiled {
    reported: std::sync::atomic::AtomicBool,
    resumed: std::sync::atomic::AtomicBool,
    _memory: crate::os::CodeMemory,
    entry: Entry,
    typed: Option<usize>,
    lock_receiver: bool,
    _operations: Vec<Arc<Operation>>,
    eliminated: usize,
    optimized: stats::Optimizations,
    unresolved: Option<Arc<[Dependency]>>,
    input: Vec<Kind>,
    preserve_locals: bool,
    return_type: runtime::TypeCheck,
    exits: Vec<Exit>,
    continuations: Vec<continuation::Point>,
    size: usize,
    lease: Option<tiered::Lease>,
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub(crate) struct LoopSite {
    method: MethodIndex,
    start: usize,
    end: usize,
}

// 每个解释器单独采样。只记住确定不能编译的循环。
pub(crate) struct LoopProfile {
    counts: [u8; 256],
    rejected: std::collections::HashSet<LoopSite>,
}

impl LoopProfile {
    pub fn new() -> Self {
        Self {
            counts: [0; 256],
            rejected: Default::default(),
        }
    }

    #[inline]
    pub fn sample(&mut self, frame: &StackFrame, op: u8) -> Option<LoopSite> {
        if frame.pc >= frame.instruction_pc || !frame.op_stack.is_empty() {
            return None;
        }
        let counter = &mut self.counts[frame.instruction_pc % 256];
        *counter += 1;
        if *counter < SAMPLE_INTERVAL {
            return None;
        }
        *counter = 0;
        let site = LoopSite {
            method: MethodIndex {
                class_id: frame.class as u32,
                method_id: frame.method_id,
            },
            start: frame.pc,
            end: frame.instruction_pc + if op == 0xc8 { 5 } else { 3 },
        };
        (!self.rejected.contains(&site)).then_some(site)
    }

    pub fn execute(
        &mut self,
        site: LoopSite,
        stack: &mut Vec<StackFrame>,
        heap: &mut Heap,
        space: &mut Metaspace,
    ) -> Result<(), Throwable> {
        let root = stack.len() - 1;
        let branch = stack[root].instruction_pc;
        run(stack, heap, space, Some(site))?;
        let pc = stack[root].pc;
        // 已经跑过至少一次回跳，说明机器码有进展。扩容后下次回跳立刻继续。
        // 首轮就因类型不匹配等原因回退时，仍隔 32 轮再尝试。
        if pc > site.start
            && (pc == site.end
                || space
                    .jit
                    .as_ref()
                    .is_some_and(|jit| jit.slots[SLOTS] < LOOP_BUDGET as u64))
        {
            self.counts[branch % 256] = SAMPLE_INTERVAL - 1;
        } else if space
            .jit
            .as_ref()
            .is_some_and(|jit| matches!(jit.loops.get(&site), Some(State::Interpreted)))
        {
            self.rejected.insert(site);
        }
        Ok(())
    }
}

enum State {
    Counting(u32),
    Waiting(u32, Arc<[Dependency]>),
    Queued(Arc<tiered::Ticket>),
    Compiled(usize),
    Interpreted,
}

// 编译时只读解释器已有的解析结果，不能为了编译提前触发类初始化。
#[derive(Clone, Copy, Debug)]
enum Dependency {
    Initialization(usize),
    StaticField(usize, u16),
    InstanceField(usize, u16),
    Allocation(usize, u16),
    Call(usize, u16),
    Type(usize, u16),
    Literal(usize, u16),
}

impl Dependency {
    fn ready(self, classes: &crate::runtime::classes::Classes, heap: &Heap) -> bool {
        match self {
            Self::Literal(id, index) => {
                compiler::literal(classes, heap, &classes[id], index).is_some()
            }
            Self::Type(id, index) => compiler::component(classes, &classes[id], index).is_some(),
            Self::Initialization(id) => classes[id].init.initialized(),
            Self::StaticField(id, index) => classes
                .cache(id)
                .static_fields
                .get(index as usize)
                .is_some(),
            Self::InstanceField(id, index) => classes
                .cache(id)
                .instance_fields
                .get(index as usize)
                .is_some(),
            Self::Allocation(id, index) => classes.cache(id).new_classes.contains_key(&index),
            Self::Call(id, index) => classes
                .cache(id)
                .parameter_layouts
                .get(index as usize)
                .is_some_and(|layout| layout.static_target.is_some() || layout.last_call.is_some()),
        }
    }
}

#[derive(Clone, Debug)]
enum CompileError {
    Unsupported(&'static str),
    Waiting(Arc<[Dependency]>),
    QueueFull,
    CodeLimit,
}

impl From<&'static str> for CompileError {
    fn from(reason: &'static str) -> Self {
        Self::Unsupported(reason)
    }
}

impl CompileError {
    fn reason(&self) -> &'static str {
        match self {
            Self::Unsupported(reason) => reason,
            Self::Waiting(deps)
                if deps
                    .iter()
                    .any(|d| matches!(d, Dependency::Initialization(_))) =>
            {
                "class-not-ready"
            }
            Self::Waiting(_) => "unresolved",
            Self::QueueFull => "queue-full",
            Self::CodeLimit => "code-limit",
        }
    }

    fn next_state(self) -> State {
        match self {
            Self::Unsupported(_) => State::Interpreted,
            Self::Waiting(deps) => State::Waiting(0, deps),
            Self::QueueFull | Self::CodeLimit => State::Counting(0),
        }
    }
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
enum Site {
    Method(MethodIndex),
    Loop(LoopSite),
}

struct Cached {
    site: Site,
    reused: bool,
    tier: Option<tiered::Tier>,
    code: Arc<Compiled>,
}

// 只在共享表将要扩容时清理，命中机器码时不扫描。保留少量空位，
// 避免每次只回收一个失效入口、下一次插入又要扫描整张表。
fn remember<K: Eq + std::hash::Hash, V>(map: &mut HashMap<K, Weak<V>>, key: K, value: &Arc<V>) {
    if map.len() == map.capacity() {
        map.retain(|_, entry| entry.strong_count() != 0);
        map.reserve(map.len() / 8);
    }
    map.insert(key, Arc::downgrade(value));
}

// 线程的 CLOCK 缓存持有强引用。共享表只用于查找，最后一个线程淘汰入口后才释放机器码。
#[derive(Default, Debug)]
pub(crate) struct CodeCache {
    worker: std::sync::OnceLock<Result<tiered::Worker, String>>,
    entries: Mutex<HashMap<Site, Weak<Compiled>>>,
    intrinsic_counts: std::sync::OnceLock<Mutex<HashMap<MethodIndex, [u64; 2]>>>,
    stats: std::sync::OnceLock<Arc<Mutex<Stats>>>,
}

pub(crate) struct Jit {
    pub(crate) tiered: bool,
    threshold: u32,
    upgrade: u32,
    sync: bool,
    capacity: usize,
    hand: usize,
    cache: Vec<Cached>,
    direct: Option<Box<[calls::Direct; calls::ENTRIES]>>,
    verbose: bool,
    stats: Option<Arc<Mutex<Stats>>>,
    methods: Vec<Vec<State>>,
    loops: HashMap<LoopSite, State>,
    backend: compiler::Backend,
    // 调用槽仅供当前线程的机器码和回退路径使用。
    slots: [u64; SLOTS + 1],
}

impl fmt::Debug for Jit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Jit")
            .field("threshold", &self.threshold)
            .finish_non_exhaustive()
    }
}

impl Metaspace {
    pub fn configure_jit(&mut self, options: &[String]) -> Result<(), String> {
        self.vm_options = options.to_vec();
        self.jit = None;
        self.classes.branches = None;
        let tiered = options.iter().any(|s| s == "-Xjit-tiered");
        let startup = tiered || options.iter().any(|s| s == "-Xjit-startup");
        if options.iter().any(|s| s == "-Xint")
            || (!startup && !options.iter().any(|s| s == "-Xjit"))
        {
            return Ok(());
        }
        let mut threshold = if tiered { 320 } else { 1000 };
        // 大应用的启动阶段会轮流使用几千个方法，避免刚编译完就被淘汰。
        let mut capacity = if startup { 4096 } else { 1024 };
        for option in options {
            if let Some(n) = option.strip_prefix("-Xjit-cache-entries=") {
                capacity = n
                    .parse::<usize>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| format!("Invalid JIT cache entries: {n}"))?;
            }
            if let Some(n) = option.strip_prefix("-Xjit-threshold=") {
                threshold = n
                    .parse::<u32>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| format!("Invalid JIT threshold: {n}"))?;
            }
        }
        self.classes.intrinsic_stats = options.iter().any(|s| s == "-Xintrinsics-stats");
        let backend = compiler::Backend::new(startup, tiered)?;
        if tiered {
            self.shared
                .code
                .worker
                .get_or_init(tiered::Worker::start)
                .as_ref()
                .map_err(Clone::clone)?;
        }
        self.jit = Some(Box::new(Jit {
            sync: options.iter().any(|o| o == "-Xjit-sync"),
            upgrade: threshold.saturating_mul(8).max(256),
            tiered,
            threshold,
            capacity,
            stats: Stats::parse(options)?.map(|stats| {
                self.shared
                    .code
                    .stats
                    .get_or_init(|| Arc::new(Mutex::new(*stats)))
                    .clone()
            }),
            hand: 0,
            cache: Vec::new(),
            direct: None,
            verbose: options.iter().any(|s| s == "-verbose:jit"),
            methods: Vec::new(),
            loops: HashMap::new(),
            backend,
            slots: [0; SLOTS + 1],
        }));
        if tiered || !startup {
            self.classes.branches = Some(profile::Branches::default());
        }
        Ok(())
    }
}

impl Jit {
    fn state_mut(&mut self, site: Site) -> &mut State {
        match site {
            Site::Method(m) => &mut self.methods[m.class_id as usize][m.method_id as usize],
            Site::Loop(site) => self.loops.get_mut(&site).unwrap(),
        }
    }

    // CLOCK：只执行过一次的入口优先淘汰。复用过的入口多留一轮，无需每次遍历整个缓存。
    fn install(&mut self, site: Site, code: Arc<Compiled>) -> usize {
        let entry = Cached {
            site,
            reused: false,
            tier: None,
            code,
        };
        let slot = if self.cache.len() < self.capacity {
            self.cache.push(entry);
            self.cache.len() - 1
        } else {
            let slot = loop {
                let slot = self.hand;
                self.hand = (self.hand + 1) % self.capacity;
                if !std::mem::take(&mut self.cache[slot].reused) {
                    break slot;
                }
            };
            let old = &mut self.cache[slot];
            if let Some(stats) = &mut self.stats {
                stats.lock().unwrap().evicted += 1;
            }
            let evicted = old.site;
            if let (Some(table), Site::Method(method)) = (&mut self.direct, evicted) {
                calls::Direct::invalidate(table, method);
            }
            *old = entry;
            // 淘汰后重新统计热度。只有不支持编译的代码才永久留在解释器。
            *self.state_mut(evicted) = State::Counting(0);
            slot
        };
        *self.state_mut(site) = State::Compiled(slot);
        slot
    }

    fn method_state(&self, target: MethodIndex) -> Option<&State> {
        self.methods
            .get(target.class_id as usize)?
            .get(target.method_id as usize)
    }
}

#[cfg(all(
    test,
    any(
        all(target_arch = "aarch64", any(target_os = "macos", target_os = "linux")),
        all(
            target_arch = "x86_64",
            any(target_os = "macos", target_os = "linux", windows)
        )
    )
))]
mod tests;
