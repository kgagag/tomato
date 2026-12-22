//! 方法级 JIT。执行上下文和计数属于当前线程，已发布的机器码可由多个线程复用。
mod calls;
mod compiler;
mod decode;
mod runtime;
mod slots;
mod stats;
use runtime::{Operation, Runtime};
use slots::{Kind, SLOTS};
use stats::Stats;

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex, Weak},
};

use crate::{
    classfile::class::{AttributeInfo, MethodAccessFlag, MethodIndex},
    common::{error::Throwable, stack_frame::StackFrame},
    interpreter::instructions::opcode_return,
    runtime::{heap::Heap, metaspace::Metaspace},
};
use cranelift_codegen::isa::CallConv;

const SAMPLE_INTERVAL: u8 = 32;
const MAX_INLINE_DEPTH: usize = 6;
const LOOP_BUDGET: i64 = 4096;

type Entry = unsafe extern "C" fn(*mut u64, *mut Heap, *mut Runtime<'_>) -> i32;

// 内联时没有真正创建 Java 栈帧。只有回退才需要这些信息。
struct SavedFrame {
    pc: usize,
    instruction_pc: usize,
    kinds: Vec<Kind>,
    callee: Option<MethodIndex>,
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
enum ResumeKind {
    Guard,
    Unsupported,
    LoopEnd,
}

enum Exit {
    Resume(Vec<SavedFrame>, ResumeKind),
    Return(usize, u8, Option<Kind>),
}

struct Compiled {
    reported: std::sync::atomic::AtomicBool,
    _memory: compiler::CodeMemory,
    entry: Entry,
    operations: Vec<Operation>,
    input: Vec<Kind>,
    preserve_locals: bool,
    exits: Vec<Exit>,
    size: usize,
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
    Compiled(usize),
    Interpreted,
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
enum Site {
    Method(MethodIndex),
    Loop(LoopSite),
}

struct Cached {
    site: Site,
    reused: bool,
    code: Arc<Compiled>,
}

// 线程的 CLOCK 缓存持有强引用。共享表只用于查找，最后一个线程淘汰入口后才释放机器码。
#[derive(Default, Debug)]
pub(crate) struct CodeCache {
    entries: Mutex<HashMap<Site, Weak<Compiled>>>,
    stats: std::sync::OnceLock<Arc<Mutex<Stats>>>,
}

pub(crate) struct Jit {
    threshold: u32,
    capacity: usize,
    hand: usize,
    cache: Vec<Cached>,
    verbose: bool,
    stats: Option<Arc<Mutex<Stats>>>,
    methods: Vec<Vec<State>>,
    loops: HashMap<LoopSite, State>,
    call_conv: CallConv,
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
        if !options.iter().any(|s| s == "-Xjit") || options.iter().any(|s| s == "-Xint") {
            return Ok(());
        }
        let mut threshold = 1000;
        let mut capacity = 1024;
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
        if !cfg!(all(
            target_pointer_width = "64",
            any(target_arch = "aarch64", target_arch = "x86_64")
        )) {
            return Err("JIT requires AArch64 or x86-64".into());
        }
        self.jit = Some(Box::new(Jit {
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
            verbose: options.iter().any(|s| s == "-verbose:jit"),
            methods: Vec::new(),
            loops: HashMap::new(),
            call_conv: compiler::host_call_conv()?,
            slots: [0; SLOTS + 1],
        }));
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
            *old = entry;
            // 淘汰后重新统计热度。只有不支持编译的代码才永久留在解释器。
            *self.state_mut(evicted) = State::Counting(0);
            slot
        };
        *self.state_mut(site) = State::Compiled(slot);
        slot
    }

    // 已经拒绝的方法不再进入编译入口，仍允许独立编译其中的循环。
    #[inline]
    pub(crate) fn interpreted(&self, target: MethodIndex) -> bool {
        matches!(
            self.methods
                .get(target.class_id as usize)
                .and_then(|m| m.get(target.method_id as usize)),
            Some(State::Interpreted)
        )
    }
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
    let first = matches!(state, State::Counting(_));
    let slot = if let State::Counting(count) = state {
        *count = count.saturating_add(if loop_end.is_some() {
            SAMPLE_INTERVAL.into()
        } else {
            1
        });
        if *count < jit.threshold {
            return Ok(());
        }
        let end = loop_end.unwrap_or(frame.code.len());
        *state = State::Interpreted;
        let site = match loop_site {
            Some(site) => Site::Loop(site),
            None => Site::Method(MethodIndex {
                class_id: frame.class as u32,
                method_id: frame.method_id,
            }),
        };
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
            let result = if MethodAccessFlag::Synchronized.is_set(method.access_flag) {
                Err("synchronized")
            } else {
                compiler::compile(
                    jit.call_conv,
                    frame,
                    &space.classes,
                    heap,
                    end,
                    loop_end.is_some(),
                )
            };
            if let (Some(stats), Some(start)) = (&mut jit.stats, start) {
                stats.lock().unwrap().compilation(
                    site,
                    result.as_ref().err().copied(),
                    start.elapsed(),
                    space,
                    jit.verbose,
                );
            }
            let Ok(c) = result else {
                return Ok(());
            };
            let mut cache = space.shared.code.entries.lock().unwrap();
            let code = cache.get(&site).and_then(Weak::upgrade).unwrap_or_else(|| {
                let code = Arc::new(c);
                cache.insert(site, Arc::downgrade(&code));
                code
            });
            jit.install(site, code)
        }
    } else if let State::Compiled(slot) = *state {
        slot
    } else {
        return Ok(());
    };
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
    // SAFETY: 编译时限制局部变量和栈深之和，入口按上述签名生成。当前线程持有模块的 Arc，退出机器码并恢复栈帧后才可暂停。
    let mut context = Runtime::new(heap, space, &compiled.operations);
    // 入口和每次直接调用都可能额外内联一层，留足恢复 Java 栈帧的空间。
    let room = crate::common::stack_frame::MAX_STACK_FRAMES - stack_depth;
    context.recursion_left = ((room - 1) / 2).min(32) as u32;
    context.methods = &jit.methods;
    context.cache = &jit.cache;
    // 每次跨方法调用都要给被内联的帧预留恢复空间。
    context.links_left = ((room + 1) / (MAX_INLINE_DEPTH + 1) - 1).min(4);
    let exit = unsafe { (compiled.entry)(slots.as_mut_ptr(), heap, &mut context) };
    if let Some(stats) = &mut jit.stats {
        stats.lock().unwrap().executed(
            cached.site,
            &compiled.exits[exit as usize],
            slots[SLOTS],
            context.pending.first(),
            space,
        );
    }
    // 刚安装时的首次执行，以及原地回退，均不计为复用。
    let reused = !first
        && !matches!(&compiled.exits[exit as usize], Exit::Resume(frames, _)
        if frames.len() == 1 && frames[0].pc == frame.pc);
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
    let result = match &compiled.exits[exit as usize] {
        Exit::Resume(frames, _) => {
            calls::restore(stack, space, frames, slots);
            // 子方法可能已经写入堆。按调用顺序恢复到实际退出位置，不能重跑 invoke。
            for call in context.pending.into_iter().rev() {
                call.resume(stack, space)?;
            }
            Ok(())
        }
        Exit::Return(pc, op, kind) => {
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
    if reused {
        jit.cache[slot].reused = true;
    }
    result
}

#[cfg(all(
    test,
    target_pointer_width = "64",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
mod tests {
    use super::*;
    use crate::classfile::class::Class;
    use crate::common::value::StackFrameValue;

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
            class_name: "Test".into(),
            method_name: "loops".into(),
            descriptor: "(I)V".into(),
            class_id: 0,
            method_id: 0,
            access_flag: MethodAccessFlag::Static as u16,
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
        assert!(space.jit.as_ref().unwrap().interpreted(target));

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
            space.jit.as_ref().unwrap().call_conv,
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
        assert!(code.operations.is_empty());
        let run = |heap: &mut Heap, id: usize| {
            let mut slots = [0u64; SLOTS + 1];
            slots[0] = id as u64;
            let mut context = Runtime::new(heap, &space, &code.operations);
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
        let mut marked = vec![false; heap.address_map.len()];
        marked[live] = true;
        heap.compact(&marked);
        assert_ne!(heap.address(live), old);
        heap.put_basic_array_element(live as u32, 0, 456);
        assert_eq!(run(&mut heap, live), Some(456));
        for id in [0, dead, u32::MAX as usize] {
            assert_eq!(run(&mut heap, id), None);
        }
        let reused = heap.create_basic_array(5, 1, 1).unwrap();
        assert_eq!(reused, dead);
        assert_eq!(run(&mut heap, reused), None);
    }

    #[test]
    fn invalid_or_unsupported_code_is_never_published() {
        let mut space = Metaspace::create();
        space.configure_jit(&["-Xjit".into()]).unwrap();
        let call_conv = space.jit.as_ref().unwrap().call_conv;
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
                compiler::compile(call_conv, &frame, &classes, &heap, frame.code.len(), false)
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
            compiler::compile(call_conv, &frame, &classes, &heap, frame.code.len(), false).unwrap();
        let mut slots = [0u64; SLOTS + 1];
        slots[0] = i32::MAX as u64;
        // SAFETY: the module is live and the slot buffer matches the compiled signature.
        let mut context = Runtime::new(&mut heap, &space, &c.operations);
        let exit = unsafe { (c.entry)(slots.as_mut_ptr(), &mut heap, &mut context) };
        assert!(matches!(
            c.exits[exit as usize],
            Exit::Return(3, 0xac, Some(Kind::Int))
        ));
        assert_eq!(slots[0] as i32, i32::MIN);
    }
}
