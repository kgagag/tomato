//! 方法级 JIT。执行上下文和计数属于当前线程，已发布的机器码可由多个线程复用。
mod arm64;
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
    _memory: arm64::CodeMemory,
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

// 热方法直接从调用者的操作数栈取参数。机器码返回前保留原参数，回退时才能补建栈帧。
pub(crate) fn invoke(
    target: MethodIndex,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let method = space.method_at(target);
    let slot = match space.jit.as_ref().and_then(|j| j.method_state(target)) {
        Some(State::Interpreted) => return push_stack_frame(stack, method),
        Some(State::Compiled(slot)) => *slot,
        _ => {
            push_stack_frame(stack, method)?;
            return run(stack, heap, space, None);
        }
    };
    if stack.len() + 1 + MAX_INLINE_DEPTH >= MAX_STACK_FRAMES
        || log::log_enabled!(log::Level::Trace)
    {
        return push_stack_frame(stack, method);
    }
    // 首次编译从校验过的局部变量表记录参数类型。热调用按这个布局边校验边写槽，
    // 不匹配时保留原参数，交给 push_stack_frame 检查方法签名。
    let args = stack.last().unwrap().argument_slice(method)?;
    let mut jit = space.jit.take().unwrap();
    if jit.tiered {
        jit.promote(slot, space, heap);
    }
    let result = if slots::arguments(args, &jit.cache[slot].code.input, &mut jit.slots) {
        enter(
            &mut jit,
            stack,
            heap,
            space,
            slot,
            false,
            Start::Direct(args.len()),
        )
    } else {
        push_stack_frame(stack, space.method_at(target))
    };
    space.jit = Some(jit);
    result
}

// 方法入口与循环回跳共用编译器。OSR 只接收空操作数栈，保证从明确的循环边界进入。
pub(crate) fn run(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    loop_site: Option<LoopSite>,
) -> Result<(), Throwable> {
    let Some(mut jit) = space.jit.take() else {
        return Ok(());
    };
    let result = execute(&mut jit, stack, heap, space, loop_site);
    space.jit = Some(jit);
    result
}

fn execute(
    jit: &mut Jit,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    loop_site: Option<LoopSite>,
) -> Result<(), Throwable> {
    // 即使全部内联帧都要恢复，也不能突破 Java 的栈深上限。
    let stack_depth = stack.len();
    if stack_depth + MAX_INLINE_DEPTH >= crate::common::stack_frame::MAX_STACK_FRAMES {
        return Ok(());
    }
    let frame = stack.last_mut().unwrap();
    if !frame.op_stack.is_empty() || log::log_enabled!(log::Level::Trace) {
        return Ok(());
    }
    let Some(class) = space.classes.get(frame.class) else {
        return Ok(());
    };
    let Some(method) = class.method_info.get(frame.method_id as usize) else {
        return Ok(());
    };
    let loop_end = loop_site.map(|site| site.end);
    // 手工构造的帧可能没有方法编号，不能误用另一个方法的机器码。
    if loop_end.is_some()
        && !method.attributes.iter().any(
            |a| matches!(a, AttributeInfo::Code(c) if std::sync::Arc::ptr_eq(&c.body, &frame.body)),
        )
    {
        return Ok(());
    }
    // 普通调用直接用类编号和方法编号索引。只有循环还需要区分起止位置。
    let state = if let Some(site) = loop_site {
        jit.loops.entry(site).or_insert(State::Counting(0))
    } else {
        if frame.class >= jit.methods.len() {
            jit.methods.resize_with(frame.class + 1, Vec::new);
        }
        let methods = &mut jit.methods[frame.class];
        if frame.method_id as usize >= methods.len() {
            methods.resize_with(class.method_info.len(), || State::Counting(0));
        }
        &mut methods[frame.method_id as usize]
    };
    // 普通和分层编译共用热度计数。只在再次达到阈值时检查依赖，
    // 任一分支就绪即可重试，不必等未走过的分支也完成解析。
    if let State::Counting(count) | State::Waiting(count, _) = state {
        *count = count.saturating_add(if loop_end.is_some() {
            SAMPLE_INTERVAL.into()
        } else {
            1
        });
        if *count < jit.threshold {
            return Ok(());
        }
        if let State::Waiting(count, deps) = state {
            if !deps.iter().any(|d| d.ready(&space.classes, heap)) {
                *count = 0;
                return Ok(());
            }
            *state = State::Counting(0);
        }
    }
    let site = loop_site.map_or(
        Site::Method(MethodIndex {
            class_id: frame.class as u32,
            method_id: frame.method_id,
        }),
        Site::Loop,
    );
    let first = matches!(state, State::Counting(_) | State::Queued(_));
    let slot = if jit.tiered && first {
        let Some(slot) = jit.baseline(site, frame, space, heap) else {
            return Ok(());
        };
        slot
    } else if let State::Counting(_) = state {
        let end = loop_end.unwrap_or(frame.code.len());
        let shared = space
            .shared
            .code
            .entries
            .lock()
            .unwrap()
            .get(&site)
            .and_then(Weak::upgrade);
        if let Some(code) = shared {
            jit.install(site, code)
        } else {
            let start = jit.stats.as_ref().map(|_| std::time::Instant::now());
            let result = compiler::compile(
                jit.backend,
                frame,
                &space.classes,
                heap,
                end,
                loop_end.is_some(),
            );
            if let (Some(stats), Some(start)) = (&mut jit.stats, start) {
                let mut stats = stats.lock().unwrap();
                if let Ok(code) = &result {
                    stats.generated(code);
                }
                stats.compilation(
                    site,
                    result.as_ref().err().map(CompileError::reason),
                    start.elapsed(),
                    space,
                    jit.verbose,
                );
            }
            let c = match result {
                Ok(code) => code,
                Err(error) => {
                    *state = error.next_state();
                    return Ok(());
                }
            };
            let mut cache = space.shared.code.entries.lock().unwrap();
            let code = cache.get(&site).and_then(Weak::upgrade).unwrap_or_else(|| {
                let code = Arc::new(c);
                remember(&mut cache, site, &code);
                code
            });
            drop(cache);
            jit.install(site, code)
        }
    } else if let State::Compiled(slot) = *state {
        slot
    } else {
        return Ok(());
    };
    if jit.tiered {
        jit.promote(slot, space, heap);
    }
    let cached = &jit.cache[slot];
    let compiled = &cached.code;
    let slots = &mut jit.slots;
    if compiled.input.len() != frame.local.len() {
        if let Some(stats) = &mut jit.stats {
            stats.lock().unwrap().skipped += 1;
        }
        return Ok(());
    }
    for (i, &v) in frame.local.iter().enumerate() {
        if compiled.input[i] == Kind::Empty && loop_site.is_some() && !compiled.preserve_locals {
            continue;
        }
        if Kind::of(v) != Some(compiled.input[i]) {
            if let Some(stats) = &mut jit.stats {
                stats.lock().unwrap().skipped += 1;
            }
            return Ok(());
        }
        slots[i] = slots::pack(v);
    }
    enter(jit, stack, heap, space, slot, first, Start::Normal)
}

enum Start {
    Normal,
    Direct(usize),
    Continue(ReturnAddress),
}

fn enter(
    jit: &mut Jit,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    slot: usize,
    first: bool,
    start: Start,
) -> Result<(), Throwable> {
    let (site, compiled, direct_args, resume) = match &start {
        Start::Continue(addr) => (
            addr.site,
            &addr.code,
            None,
            addr.code.continuations[addr.index].entry,
        ),
        _ => {
            let cached = &jit.cache[slot];
            let args = if let Start::Direct(n) = start {
                Some(n)
            } else {
                None
            };
            (cached.site, &cached.code, args, 0)
        }
    };
    let slots = &mut jit.slots;
    let frame = stack.last().unwrap();
    let loop_end = match site {
        Site::Loop(site) => Some(site.end),
        Site::Method(_) => None,
    };
    let start_pc = if direct_args.is_some() { 0 } else { frame.pc };
    // 直接调用仍占用一层逻辑栈深，回退时一定要有空间恢复它。
    let stack_depth = stack.len() + usize::from(direct_args.is_some());
    // 重入点和 OSR 已有持锁的 Java 帧。新调用遇到竞争时，先交回解释器再等待。
    let guard = if compiled.lock_receiver && resume == 0 {
        let Some(guard) = calls::try_lock(space, frame.thread_object, slots[0] as u32) else {
            if direct_args.is_some() {
                push_stack_frame(stack, space.method_at(site.method()))?;
            }
            return Ok(());
        };
        Some(guard)
    } else {
        None
    };
    let mut context = Runtime::new(heap, space);
    if let Some(table) = &jit.direct {
        context.direct = table;
    }
    context.thread_object = frame.thread_object;
    // 先预留入口的内联帧。每次自调用还要容纳方法自身和它展开的所有 Java 帧。
    let room = crate::common::stack_frame::MAX_STACK_FRAMES - stack_depth;
    context.recursion_left = ((room - MAX_SELF_INLINE) / (1 + MAX_SELF_INLINE)).min(32) as u32;
    context.resume = resume;
    if !matches!(start, Start::Continue(_)) {
        context.tier = jit.cache[slot].tier.as_ref();
    }
    context.methods = &jit.methods;
    context.cache = &jit.cache;
    // 每次跨方法调用都要给被内联的帧预留恢复空间。
    context.links_left =
        ((room + 1) / (MAX_INLINE_DEPTH + 1) - 1).min(if jit.tiered { MAX_LINKS } else { 4 });
    let mut resumed = 0;
    let exit = loop {
        // SAFETY: 槽数在编译时检查。整个调用和暂停期间都持有模块的 Arc。
        let id = unsafe { (compiled.entry)(slots.as_mut_ptr(), heap, &mut context) };
        let Exit::Resume(frames, ResumeKind::Poll(Some(entry))) = &compiled.exits[id as usize]
        else {
            break id;
        };
        // 升级请求走原来的换代流程。多层机器码已分别保存现场，先统一去优化再交根。
        if !context.safepoint || frames.len() != 1 || !context.pending.is_empty() {
            break id;
        }
        frames[0].poll(heap, stack, site.method(), direct_args.is_some(), slots);
        // 安全点可能搬迁对象，不能再用旧引用查缓存。
        context.last_hash = (0, 0);
        context.last_class = None;
        context.safepoint = false;
        context.resume = *entry;
        context.reference_base = heap.jit_reference_base();
        context.epoch = heap.tlab_epoch();
        resumed += 1;
    };
    if let Some(stats) = &mut jit.stats {
        let mut stats = stats.lock().unwrap();
        stats.typed_calls += context.typed_calls;
        stats.polls += context.polls;
        stats.call_refills += context.call_refills;
        stats.poll_resumes += resumed;
        stats.poll_deopts += u64::from(context.safepoint);
        if let Some(cause) = context.missed {
            *stats.misses.entry(cause).or_default() += 1;
        }
        stats.executed(
            site,
            &compiled.exits[exit as usize],
            slots[SLOTS],
            context.pending.first(),
            space,
        );
    }
    let frame = stack.last().unwrap();
    // 刚安装时的首次执行，以及原地回退，均不计为复用。
    let reused = !first
        && !matches!(&compiled.exits[exit as usize], Exit::Resume(frames, _)
        if frames.len() == 1 && frames[0].pc == start_pc);
    if first
        && jit.verbose
        && !compiled
            .reported
            .swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        eprintln!(
            "[jit] executed {} {}.{}{} pc={}..{} bytes={} exit={}",
            if loop_end.is_some() { "loop" } else { "method" },
            frame.class_name,
            frame.method_name,
            frame.descriptor,
            frame.pc,
            loop_end.unwrap_or(frame.code.len()),
            compiled.size,
            match &compiled.exits[exit as usize] {
                Exit::Return(..) => "return",
                Exit::Resume(_, ResumeKind::LoopEnd) => "loop-end",
                Exit::Resume(..) => "resume",
            }
        );
    }
    // 机器码之间的调用和长循环也能升级。等这一批机器码全部退出后再发布。
    let mut promote = context.promote;
    let exit = &compiled.exits[exit as usize];
    // 首次优化可能早于某个分支的解析。只计真正退出的方法，不把整条调用链记为失配。
    if jit.tiered && promote.is_none() {
        let origin = if let Some(call) = context.pending.first() {
            Some((call.slot, call.exit))
        } else {
            (resume == 0).then_some((slot, exit))
        };
        if let Some((i, Exit::Resume(_, ResumeKind::Unsupported))) = origin {
            if jit.cache[i].tier.as_ref().is_some_and(|t| t.unsupported()) {
                promote = Some(i);
            }
        }
    }
    if jit.tiered && resume == 0 {
        let iterations = (LOOP_BUDGET as u64).saturating_sub(slots[SLOTS]) as u32;
        if iterations > 0
            && jit.cache[slot]
                .tier
                .as_ref()
                .is_some_and(|t| t.hot(iterations))
        {
            promote = Some(slot);
        }
    }
    if let Some(argc) = direct_args {
        if let Exit::Return(_, _, kind) = exit {
            if calls::return_to_caller(
                stack.last_mut().unwrap(),
                argc,
                &compiled.return_type.text,
                *kind,
                slots[0],
                heap,
                space,
            ) {
                drop(guard);
                jit.cache[slot].reused = true;
                if let Some(hot) = promote {
                    jit.promote(hot, space, heap);
                }
                return Ok(());
            }
        }
        // 遇到异常或未支持的字节码时恢复实际退出位置，不能重跑已执行的写操作。
        let Site::Method(target) = site else {
            unreachable!()
        };
        push_stack_frame(stack, space.method_at(target))?;
    }
    if let Some(guard) = guard {
        stack.last_mut().unwrap().method_lock = MethodLock::Held { _guard: guard };
    }
    let result = match exit {
        Exit::Resume(frames, _) => {
            continuation::save(stack.last_mut().unwrap(), compiled, site, frames);
            calls::restore(stack, space, frames, slots);
            // 子方法可能已经写入堆。按调用顺序恢复到实际退出位置，不能重跑 invoke。
            for call in context.pending.into_iter().rev() {
                call.resume(stack, space)?;
            }
            if context.safepoint {
                heap.roots.poll_slots(stack, None);
            }
            Ok(())
        }
        Exit::Return(pc, op, kind) => {
            let frame = stack.last_mut().unwrap();
            frame.pc = *pc;
            frame.instruction_pc = *pc;
            if let Some(k) = kind {
                frame.op_stack.push(k.unpack(slots[0]));
            }
            match op {
                0xb0 => opcode_return::areturn(stack, heap, space),
                0xb1 => opcode_return::_return(stack),
                _ => opcode_return::return_value(stack, *op),
            }
        }
    };
    if reused && resume == 0 {
        jit.cache[slot].reused = true;
    }
    if let Some(hot) = promote {
        jit.promote(hot, space, heap);
    }
    result
}

#[cfg(all(
    test,
    target_pointer_width = "64",
    target_arch = "aarch64",
    any(target_os = "macos", target_os = "linux")
))]
mod tests {
    use super::*;
    use crate::classfile::class::Class;
    use crate::common::value::StackFrameValue;

    #[test]
    fn safepoint_map_ignores_null_numbers_and_unused_slots() {
        use Kind::*;
        let frame = SavedFrame {
            pc: 10,
            instruction_pc: 10,
            kinds: vec![Ref, Int, Long, Tail, Float, Double, Tail, Empty, Ref, Ref],
            callee: None,
        };
        assert_eq!(frame.references(&[8, 1, 2, 3, 4, 5, 6, 7, 0, 9]), [8, 9]);
    }

    #[test]
    fn shared_code_table_reclaims_only_dead_entries_before_growth() {
        let mut map = HashMap::with_capacity(8);
        let capacity = map.capacity();
        let live = Arc::new(42);
        remember(&mut map, 0, &live);
        for key in 1..capacity {
            remember(&mut map, key, &Arc::new(0));
        }
        remember(&mut map, capacity, &live);
        assert_eq!(map.len(), 2);
        assert!(map.capacity() <= capacity);
        assert!(Arc::ptr_eq(&map[&0].upgrade().unwrap(), &live));
        assert_eq!(Arc::strong_count(&live), 1);
    }

    #[test]
    fn jit_is_opt_in_and_threshold_must_be_positive() {
        let mut space = Metaspace::create();
        space.configure_jit(&[]).unwrap();
        assert!(space.jit.is_none());
        space
            .configure_jit(&["-Xint".into(), "-Xjit".into()])
            .unwrap();
        assert!(space.jit.is_none());
        assert!(space
            .configure_jit(&["-Xjit".into(), "-Xjit-threshold=0".into()])
            .is_err());
        assert!(space
            .configure_jit(&["-Xjit".into(), "-Xjit-cache-entries=0".into()])
            .is_err());
    }

    #[test]
    fn startup_jit_honors_explicit_settings_and_interpreter_mode() {
        let mut space = Metaspace::create();
        space.configure_jit(&["-Xjit-startup".into()]).unwrap();
        assert_eq!(space.jit.as_ref().unwrap().capacity, 4096);
        space
            .configure_jit(&[
                "-Xjit-startup".into(),
                "-Xjit-cache-entries=12".into(),
                "-Xjit-threshold=5".into(),
            ])
            .unwrap();
        let jit = space.jit.as_ref().unwrap();
        assert_eq!((jit.capacity, jit.threshold), (12, 5));
        space
            .configure_jit(&["-Xint".into(), "-Xjit-startup".into()])
            .unwrap();
        assert!(space.jit.is_none());
    }

    #[test]
    fn tiered_compiler_is_opt_in_and_shared_only_within_a_vm() {
        let mut space = Metaspace::create();
        space
            .configure_jit(&["-Xjit-tiered".into(), "-Xint".into()])
            .unwrap();
        assert!(space.jit.is_none());
        assert!(space.shared.code.worker.get().is_none());
        space.configure_jit(&["-Xjit-tiered".into()]).unwrap();
        let jit = space.jit.as_ref().unwrap();
        assert!(jit.tiered && !jit.sync);
        assert_eq!((jit.threshold, jit.upgrade), (320, 2560));
        assert!(space.shared.code.worker.get().unwrap().is_ok());
        let other = Metaspace::create();
        assert!(other.shared.code.worker.get().is_none());
    }

    #[test]
    fn tiered_wide_local_runs_in_machine_code() {
        let mut space = Metaspace::create();
        space.classes.push(Class::new());
        let mut heap = Heap::with_limit(64);
        let mut frame = StackFrame::new(
            0,
            1,
            261,
            vec![0xc4, 0x84, 1, 4, 0xfc, 0x18, 0xc4, 0x15, 1, 4, 0xac],
            "wide".into(),
            "()I".into(),
            "Test".into(),
        );
        frame.local[260] = StackFrameValue::Int(1234);
        for startup in [true, false] {
            let backend = compiler::Backend::new(startup, true).unwrap();
            let code = compiler::compile(
                backend,
                &frame,
                &space.classes,
                &heap,
                frame.code.len(),
                false,
            )
            .unwrap();
            let mut slots = [0u64; SLOTS + 1];
            slots[260] = 1234;
            let mut context = Runtime::new(&mut heap, &space);
            // SAFETY: slots includes the wide local and code owns the live module.
            let id = unsafe { (code.entry)(slots.as_mut_ptr(), &mut heap, &mut context) };
            assert!(matches!(
                code.exits[id as usize],
                Exit::Return(10, 0xac, Some(Kind::Int))
            ));
            assert_eq!(slots[0], 234);
        }
    }

    #[test]
    fn jit_stats_require_an_active_jit_and_positive_interval() {
        let mut space = Metaspace::create();
        space.configure_jit(&["-Xjit-stats".into()]).unwrap();
        assert!(!space.jit_stats_enabled());
        space.configure_jit(&["-Xjit".into()]).unwrap();
        assert!(!space.jit_stats_enabled());
        space
            .configure_jit(&["-Xjit".into(), "-Xjit-stats=5".into()])
            .unwrap();
        assert!(space.jit_stats_enabled());
        for interval in ["0", "-1", "abc", ""] {
            assert!(space
                .configure_jit(&["-Xjit".into(), format!("-Xjit-stats={interval}")])
                .is_err());
        }
    }

    #[test]
    fn rejected_loop_skips_resampling_without_disabling_other_loops() {
        use crate::classfile::class::{CodeAttribute, MethodInfo};
        use crate::common::stack_frame::create_stack_frame;
        let mut space = Metaspace::create();
        space
            .configure_jit(&["-Xjit".into(), "-Xjit-threshold=1".into()])
            .unwrap();
        let mut heap = Heap::with_limit(64);
        let bytes = vec![
            0xb2, 0, 1, 0x00, 0x9a, 0xff, 0xfc, // getstatic, nop, ifne 0
            0x84, 0, 0xff, 0x1a, 0x9d, 0xff, 0xfc, 0xb1, // do { --i; } while (i > 0)
        ];
        let method = MethodInfo {
            body: crate::classfile::class::MethodBody {
                class_name: "Test".into(),
                method_name: "loops".into(),
                descriptor: "(I)V".into(),
                ..Default::default()
            }
            .into(),
            class_id: 0,
            method_id: 0,
            access_flag: crate::classfile::class::MethodAccessFlag::Static as u16,
            name_index: 0,
            descriptor_index: 0,
            attributes_count: 1,
            param: vec![crate::common::param::DataType::Int],
            attributes: vec![AttributeInfo::Code(CodeAttribute::new(
                1,
                1,
                bytes.len() as u32,
                bytes,
                0,
                vec![],
            ))],
        };
        let mut stack = vec![create_stack_frame(&method).unwrap()];
        let mut class = Class::new();
        class.method_info.push(method);
        space.classes.push(class);
        stack[0].local[0] = StackFrameValue::Int(100);
        run(&mut stack, &mut heap, &mut space, None).unwrap();
        let target = MethodIndex {
            class_id: 0,
            method_id: 0,
        };
        assert!(matches!(
            space.jit.as_ref().unwrap().method_state(target),
            Some(State::Interpreted)
        ));

        let mut profile = LoopProfile::new();
        stack[0].instruction_pc = 4;
        let site = (0..SAMPLE_INTERVAL)
            .find_map(|_| profile.sample(&stack[0], 0x9a))
            .unwrap();
        profile
            .execute(site, &mut stack, &mut heap, &mut space)
            .unwrap();
        // 后续采样跳过已经拒绝的位置。
        for _ in 0..SAMPLE_INTERVAL * 2 {
            assert!(profile.sample(&stack[0], 0x9a).is_none());
        }

        stack[0].pc = 7;
        stack[0].instruction_pc = 11;
        let site = (0..SAMPLE_INTERVAL)
            .find_map(|_| profile.sample(&stack[0], 0x9d))
            .unwrap();
        profile
            .execute(site, &mut stack, &mut heap, &mut space)
            .unwrap();
        assert_eq!(stack[0].pc, 14);
        assert!(matches!(stack[0].local[0], StackFrameValue::Int(0)));
    }

    #[test]
    fn compiled_array_load_follows_compaction_and_rejects_invalid_ids() {
        let mut space = Metaspace::create();
        space.configure_jit(&["-Xjit".into()]).unwrap();
        let mut heap = Heap::with_limit(256);
        let dead = heap.create_basic_array(10, 3, 1).unwrap();
        let live = heap.create_basic_array(10, 1, 1).unwrap();
        heap.put_basic_array_element(live as u32, 0, 123);
        let mut frame = StackFrame::new(
            0,
            2,
            1,
            vec![0x2a, 0x03, 0x2e, 0xac],
            "first".into(),
            "([I)I".into(),
            "Test".into(),
        );
        frame.local[0] = StackFrameValue::Reference(live as u32);
        let code = compiler::compile(
            space.jit.as_ref().unwrap().backend,
            &frame,
            &{
                let mut c = crate::runtime::classes::Classes::default();
                c.push(Class::new());
                c
            },
            &heap,
            frame.code.len(),
            false,
        )
        .unwrap();
        // iaload 应当只用机器指令，不需要调用运行时函数。
        assert!(code._operations.is_empty());
        let run = |heap: &mut Heap, id: usize| {
            let mut slots = [0u64; SLOTS + 1];
            slots[0] = id as u64;
            let mut context = Runtime::new(heap, &space);
            // SAFETY: code 持有机器码，当前调用独占堆和临时槽。
            let exit = unsafe { (code.entry)(slots.as_mut_ptr(), heap, &mut context) };
            match &code.exits[exit as usize] {
                Exit::Return(..) => Some(slots[0]),
                Exit::Resume(frames, _) => {
                    assert_eq!(frames[0].pc, 2);
                    None
                }
            }
        };
        assert_eq!(run(&mut heap, live), Some(123));
        let old = heap.address(live);
        let marked = crate::memory::bitmap::Bitmap::new(heap.id_limit());
        marked.insert(live);
        let pins = crate::memory::bitmap::Bitmap::new(heap.id_limit());
        let moved = heap.compact(&marked, &pins, &heap.fields.lock().unwrap());
        let previous = live;
        let live = moved.get(live as u32) as usize;
        assert_eq!(live, dead);
        assert_ne!(heap.address(live), old);
        heap.put_basic_array_element(live as u32, 0, 456);
        assert_eq!(run(&mut heap, live), Some(456));
        for id in [0, previous, u32::MAX as usize] {
            assert_eq!(run(&mut heap, id), None);
        }
        let reused = heap.create_basic_array(5, 1, 1).unwrap();
        assert_eq!(heap.address(reused), 16);
        assert_eq!(run(&mut heap, reused), None);

        // 同一份机器码先遇到未分配的页，再从新发布的第二页读值。
        let page = crate::runtime::heap::PAGE_SIZE;
        let mut larger = Heap::with_limit(page * 32);
        assert_eq!(run(&mut larger, page), None);
        for _ in 1..page {
            larger.create_basic_array(8, 0, 1).unwrap();
        }
        let next = larger.create_basic_array(10, 1, 1).unwrap();
        assert_eq!(next, page);
        larger.put_basic_array_element(next as u32, 0, 789);
        assert_eq!(run(&mut larger, next), Some(789));
    }

    #[test]
    fn invalid_or_unsupported_code_is_never_published() {
        let mut space = Metaspace::create();
        space.configure_jit(&["-Xjit".into()]).unwrap();
        let backend = space.jit.as_ref().unwrap().backend;
        let mut classes = crate::runtime::classes::Classes::default();
        classes.push(Class::new());
        let mut heap = Heap::with_limit(64);
        for code in [
            vec![0x10],                         // truncated bipush
            vec![0x60, 0xac],                   // stack underflow
            vec![0x1b, 0xac],                   // invalid local
            vec![0x03, 0x03, 0x60, 0xac],       // exceeds max_stack
            vec![0xa7, 0, 1, 0xac],             // jump into an instruction
            vec![0x03, 0x99, 0, 4, 0x04, 0xac], // inconsistent branch stacks
            // Both branches write local 0, but iload_0 cannot read a reference.
            vec![
                0x03, 0x99, 0, 8, 0x01, 0x4b, 0xa7, 0, 5, 0x03, 0x3b, 0x1a, 0xac,
            ],
            vec![0x03],             // no return
            vec![0xb2, 0, 1, 0xac], // getstatic
        ] {
            let frame = StackFrame::new(0, 1, 1, code, "calc".into(), "(I)I".into(), "Test".into());
            assert!(
                compiler::compile(backend, &frame, &classes, &heap, frame.code.len(), false)
                    .is_err()
            );
        }
        // A failed translation must leave the module usable.
        let mut frame = StackFrame::new(
            0,
            2,
            1,
            vec![0x1a, 0x04, 0x60, 0xac],
            "calc".into(),
            "(I)I".into(),
            "Test".into(),
        );
        frame.local[0] = StackFrameValue::Int(i32::MAX);
        let c =
            compiler::compile(backend, &frame, &classes, &heap, frame.code.len(), false).unwrap();
        let mut slots = [0u64; SLOTS + 1];
        slots[0] = i32::MAX as u64;
        // SAFETY: the module is live and the slot buffer matches the compiled signature.
        let mut context = Runtime::new(&mut heap, &space);
        let exit = unsafe { (c.entry)(slots.as_mut_ptr(), &mut heap, &mut context) };
        assert!(matches!(
            c.exits[exit as usize],
            Exit::Return(3, 0xac, Some(Kind::Int))
        ));
        assert_eq!(slots[0] as i32, i32::MIN);
    }
}
