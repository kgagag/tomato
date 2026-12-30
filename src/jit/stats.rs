//! 仅在 -Xjit-stats 下启用。按 Java 方法和字节码位置累计，缓存淘汰不清零。
use super::{AttributeInfo, Exit, Metaspace, MethodIndex, ResumeKind, Site};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

// 编译结束时计一次，不给机器码的热路径插入计数指令。
#[derive(Debug, Default)]
pub(super) struct Optimizations {
    pub candidates: usize,
    pub paths: usize,
    pub kernels: usize,
    pub references: usize,
}

#[derive(Debug, Default)]
pub(super) struct Stats {
    interval: u64,
    compiled: u64,
    compile_time: Duration,
    rejected: BTreeMap<&'static str, (u64, Site)>,
    pub evicted: u64,
    pub skipped: u64,
    pub continued: u64,
    pub typed_calls: u64,
    pub polls: u64,
    pub call_refills: u64,
    pub poll_resumes: u64,
    pub poll_deopts: u64,
    pub misses: BTreeMap<&'static str, u64>,
    pub promoted: u64,
    pub refreshed: u64,
    pub queued: u64,
    pub shared: u64,
    pub code_bytes: usize,
    eliminated: usize,
    optimized: Optimizations,
    executions: u64,
    returns: u64,
    loop_ends: u64,
    budget: u64,
    samples: HashMap<MethodIndex, u64>,
    hits: HashMap<Site, u64>,
    completed: HashMap<Site, u64>,
    fallbacks: HashMap<(MethodIndex, usize, ResumeKind), u64>,
}

impl Site {
    pub(super) fn method(self) -> MethodIndex {
        match self {
            Site::Method(m) => m,
            Site::Loop(l) => l.method,
        }
    }

    fn label(self, space: &Metaspace) -> String {
        let m = space.method_at(self.method());
        let mut name = format!("{}.{}{}", m.class_name, m.method_name, m.descriptor);
        if let Site::Loop(l) = self {
            name.push_str(&format!(" loop={}..{}", l.start, l.end));
        }
        name
    }
}

impl Metaspace {
    // 每次解释器预算耗尽时抽样。它反映解释指令分布，不是 CPU 时间。
    pub(crate) fn sample_interpreter(&self, frame: &crate::common::stack_frame::StackFrame) {
        let Some(stats) = self.jit.as_ref().and_then(|j| j.stats.as_ref()) else {
            return;
        };
        let method = MethodIndex {
            class_id: frame.class as u32,
            method_id: frame.method_id,
        };
        if self
            .classes
            .get(frame.class)
            .and_then(|c| c.method_info.get(frame.method_id as usize))
            .is_some()
        {
            *stats.lock().unwrap().samples.entry(method).or_default() += 1;
        }
    }
    pub fn jit_stats_enabled(&self) -> bool {
        self.jit.as_ref().is_some_and(|jit| jit.stats.is_some())
    }

    pub fn report_jit_stats(&self) {
        let Some(jit) = &self.jit else { return };
        if let Some(stats) = &jit.stats {
            let limit = if jit.verbose { usize::MAX } else { 10 };
            crate::cpu::report();
            stats.lock().unwrap().report(self, "final", limit);
        }
    }
}

impl Stats {
    pub fn parse(options: &[String]) -> Result<Option<Box<Self>>, String> {
        let mut stats = None;
        for option in options {
            let interval = if option == "-Xjit-stats" {
                0
            } else if let Some(n) = option.strip_prefix("-Xjit-stats=") {
                n.parse::<u64>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| format!("Invalid JIT stats interval: {n}"))?
            } else {
                continue;
            };
            stats = Some(Box::new(Self {
                interval,
                ..Self::default()
            }));
        }
        Ok(stats)
    }

    pub fn generated(&mut self, code: &super::Compiled) {
        self.code_bytes += code.size;
        self.eliminated += code.eliminated;
        self.optimized.candidates += code.optimized.candidates;
        self.optimized.paths += code.optimized.paths;
        self.optimized.kernels += code.optimized.kernels;
        self.optimized.references += code.optimized.references;
    }

    pub fn compilation(
        &mut self,
        site: Site,
        error: Option<&'static str>,
        elapsed: Duration,
        space: &Metaspace,
        verbose: bool,
    ) {
        self.compile_time += elapsed;
        if let Some(reason) = error {
            self.rejected.entry(reason).or_insert((0, site)).0 += 1;
            if verbose {
                eprintln!("[jit-stats] rejected {reason} {}", site.label(space));
            }
        } else {
            self.compiled += 1;
        }
    }

    pub fn executed(
        &mut self,
        site: Site,
        exit: &Exit,
        fuel: u64,
        pending: Option<&super::calls::Pending>,
        space: &Metaspace,
    ) {
        self.executions += 1;
        *self.hits.entry(site).or_default() += 1;
        // 执行次数归入口，回退原因归最内层实际退出的方法。
        let (origin, exit, fuel) = match pending {
            Some(call) if matches!(call.exit, Exit::Resume(..)) => {
                (call.target, call.exit, call.fuel)
            }
            _ => (site.method(), exit, fuel),
        };
        match exit {
            Exit::Return(..) => {
                self.returns += 1;
                *self.completed.entry(site).or_default() += 1;
            }
            Exit::Resume(_, ResumeKind::LoopEnd) => self.loop_ends += 1,
            Exit::Resume(_, ResumeKind::Poll(_)) if fuel == 0 => self.budget += 1,
            Exit::Resume(frames, kind) => {
                // 内联时，真正回退的指令在最内层方法，父帧记录了它的编号。
                let method = frames.iter().rev().find_map(|f| f.callee).unwrap_or(origin);
                let pc = frames.last().unwrap().pc;
                *self.fallbacks.entry((method, pc, *kind)).or_default() += 1;
            }
        }
        if self.interval > 0 && self.executions.is_multiple_of(self.interval) {
            self.report(space, "snapshot", 10);
        }
    }

    fn report(&self, space: &Metaspace, phase: &str, limit: usize) {
        let rejected: u64 = self.rejected.values().map(|v| v.0).sum();
        let fallbacks: u64 = self.fallbacks.values().sum();
        eprintln!("[jit-stats] {phase} compiled={} rejected={rejected} compile_ms={:.2} evicted={} skipped={} executions={} returns={} loop_ends={} budget={} fallbacks={fallbacks}",
            self.compiled, self.compile_time.as_secs_f64() * 1000.0, self.evicted, self.skipped, self.executions, self.returns, self.loop_ends, self.budget);
        eprintln!(
            "[jit-stats] safepoints polls={} resumed={} deoptimized={}",
            self.polls, self.poll_resumes, self.poll_deopts
        );
        let opt = &self.optimized;
        eprintln!(
            "[jit-stats] optimizations loop_candidates={} fast_loops={} kernels={} reused_refs={}",
            opt.candidates, opt.paths, opt.kernels, opt.references
        );
        if self.queued > 0 {
            eprintln!(
                "[jit-stats] tier queued={} promoted={} shared={} generated_bytes={} eliminated={} refreshed={}",
                self.queued, self.promoted, self.shared, self.code_bytes, self.eliminated, self.refreshed
            );
        }
        if self.continued != 0 || self.typed_calls != 0 {
            eprintln!(
                "[jit-stats] bridge continued={} typed={}",
                self.continued, self.typed_calls
            );
        }
        eprintln!("[jit-stats] calls refills={}", self.call_refills);
        for (cause, count) in &self.misses {
            eprintln!("[jit-stats] link-miss {cause} count={count}");
        }
        for (reason, (count, example)) in &self.rejected {
            eprintln!(
                "[jit-stats] reject {reason} count={count} example={}",
                example.label(space)
            );
        }
        let mut ops = BTreeMap::new();
        let mut locations = vec![];
        for (&(method, pc, kind), &count) in &self.fallbacks {
            let op = space
                .method_at(method)
                .attributes
                .iter()
                .find_map(|a| match a {
                    AttributeInfo::Code(c) => c.body.code.get(pc).copied(),
                    _ => None,
                });
            let cause = match kind {
                ResumeKind::Guard => "guard",
                ResumeKind::LoopArray => "loop-array",
                ResumeKind::Poll(_) => "poll",
                ResumeKind::Unsupported => "unsupported",
                ResumeKind::LoopEnd => unreachable!(),
            };
            let opcode = op.map(mnemonic).unwrap_or_else(|| "unknown".into());
            *ops.entry(opcode.clone()).or_insert(0) += count;
            let name = Site::Method(method).label(space);
            locations.push((count, format!("{cause} {opcode} {name} pc={pc}")));
        }
        top(
            "opcode",
            usize::MAX,
            ops.into_iter().map(|(name, n)| (n, name)).collect(),
        );
        top("fallback", limit, locations);
        top(
            "interpreted",
            limit,
            self.samples
                .iter()
                .map(|(&method, &n)| (n, Site::Method(method).label(space)))
                .collect(),
        );
        top(
            "hot",
            limit,
            self.hits
                .iter()
                .map(|(site, n)| (*n, site.label(space)))
                .collect(),
        );
        if limit == usize::MAX {
            top(
                "returned",
                limit,
                self.completed
                    .iter()
                    .map(|(site, n)| (*n, site.label(space)))
                    .collect(),
            );
        }
    }
}

fn top(label: &str, limit: usize, mut rows: Vec<(u64, String)>) {
    rows.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (count, name) in rows.into_iter().take(limit) {
        eprintln!("[jit-stats] {label} count={count} {name}");
    }
}

fn mnemonic(op: u8) -> String {
    match op {
        0x12..=0x14 => ["ldc", "ldc_w", "ldc2_w"][(op - 0x12) as usize],
        0x2e..=0x35 => [
            "iaload", "laload", "faload", "daload", "aaload", "baload", "caload", "saload",
        ][(op - 0x2e) as usize],
        0x4f..=0x56 => [
            "iastore", "lastore", "fastore", "dastore", "aastore", "bastore", "castore", "sastore",
        ][(op - 0x4f) as usize],
        0x6c => "idiv",
        0x6d => "ldiv",
        0x70 => "irem",
        0x71 => "lrem",
        0xb2 => "getstatic",
        0xb3 => "putstatic",
        0xb4 => "getfield",
        0xb5 => "putfield",
        0xb6 => "invokevirtual",
        0xb7 => "invokespecial",
        0xb8 => "invokestatic",
        0xb9 => "invokeinterface",
        0xba => "invokedynamic",
        0xbb => "new",
        0xbc => "newarray",
        0xbd => "anewarray",
        0xbe => "arraylength",
        0xbf => "athrow",
        0xc0 => "checkcast",
        0xc1 => "instanceof",
        0xc2 => "monitorenter",
        0xc3 => "monitorexit",
        0xc5 => "multianewarray",
        _ => return format!("0x{op:02x}"),
    }
    .into()
}
