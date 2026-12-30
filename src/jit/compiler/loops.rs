//! 把一条可在提交写入前重试的循环路径分成首轮和后续轮次。
//! 首轮按原顺序检查并读取不变量。后续轮次复用它们，遇到分支变化就从本轮开头重走原代码。
mod affine;
mod bounds;
mod kernel;

use super::hashmap::Insert;
use crate::jit::ir::{Type::*, *};
use std::collections::{HashMap, HashSet, VecDeque};

const MAX_FAST_LOOPS: usize = 3;
const MAX_KERNELS: usize = 2;
const SHORT_LOOP: usize = 64;
const MAX_GUARDED_LOOP_VALUES: usize = 160;

// 扫描循环只有游标和安全点预算随回跳改变，其余局部变量沿用入口的值。
#[derive(Clone, Copy)]
pub(super) struct Scan {
    pub cursor: Value,
    pub fuel: Value,
    pub branch: Inst,
    pub advance_if: bool,
    pub ptr: Value,
    pub offset: i32,
}

// 优化路径只复制引用相等的一侧。引用不同时的内容比较在循环生成后补齐。
pub(super) struct StringCompare {
    pub start: Block,
    pub left: Value,
    pub right: Value,
    pub pass: Block,
    pub fail: Block,
}

#[derive(Default)]
pub(super) struct Deferred {
    pub comparisons: Vec<StringCompare>,
    pub inserts: Vec<PendingInsert>,
}

pub(super) struct PendingInsert {
    pub site: Insert,
    pub search: Block,
    pub vacant: Block,
    pub commit: Block,
    pub done: Block,
    pub fail: Block,
}

#[derive(Default)]
pub(super) struct Loops {
    pub optimized: usize,
    pub backedges: Vec<(usize, Inst)>,      // 内联深度和回跳
    pub links: HashSet<Value>,              // 从已验证的引用槽读取的值，地址已经包含偏移
    pub array_reads: HashMap<Value, Value>, // 元素读取结果 -> 来源数组
    pub sync_blocks: HashSet<Block>,        // volatile、原子操作和监视器的入口
    pub final_reads: HashSet<Inst>,         // 已初始化类的非 volatile 静态 final 基本类型读取
    pub null_edges: HashMap<Block, usize>,
    pub cold_edges: HashMap<Block, usize>,
    pub int_fields: HashMap<Inst, u32>, // 普通 int 实例字段的读写位置
    pub private: HashMap<Inst, Value>,  // 写入点 -> 是否仍是未逃逸的新对象
    pub replacements: HashMap<Inst, Value>, // 覆盖节点值的写入点 -> 本次查找的桶数组
    pub chains: HashMap<Block, Scan>,
    pub identity: HashMap<Inst, usize>, // if_acmpeq / if_acmpne 的引用相等边
    pub strings: HashMap<Inst, [Value; 2]>, // 仅标记明确允许比较字符串内容的分支
    pub deferred: Deferred,
    pub inserts: HashMap<Inst, Insert>,
    pub misses: Vec<Block>, // 从堆重读跟踪字段或直接返回 null 的分支
}

fn branches(f: &Function, block: Block) -> Option<&[BlockCall]> {
    let edges = &f.insts[f.last_inst(block)?].edges;
    (!edges.is_empty()).then_some(edges)
}

// 在找路径时就跳过不能复制的指令，避免较短的慢路径挤掉可优化的路径。
fn computation(op: Op) -> bool {
    use Op::*;
    matches!(
        op,
        Iconst(_)
            | Icmp(_)
            | Bitcast
            | Fadd
            | Fsub
            | Fmul
            | Fdiv
            | Iabs | Clz | ReverseBits | ReverseBytes | RotateRight | BitCount
            | Sqrt | Floor | Ceil | Rint
            | Fneg
            | FromInt
            | ToInt
            | FloatWidth
            | Iadd
            | Isub
            | Imul
            | Band
            | Bor
            | Bxor
            | Ishl
            | Ushr
            | Sshr
            | Uextend
            | Sextend
            | Ireduce
            | Select
            | Smin
            | Smax
            | Load(..)
            // 复制的路径没有 Write 或调用，局部缓存直到下一次回退才可能改变。
            | Read(_)
            | AtomicLoad
            | GcFlag
            | StartBit
    )
}

fn integer(f: &Function, v: Value) -> Option<i64> {
    f.constant(v)
}

// 内联参数可能经过多个块才被比较。此时 args 已经沿候选路径还原到来源。
fn constant_comparison(f: &Function, cond: IntCC, args: &[Value]) -> Option<bool> {
    let (a, b) = (integer(f, args[0])?, integer(f, args[1])?);
    use IntCC::*;
    Some(match cond {
        Equal => a == b,
        NotEqual => a != b,
        SignedLessThan => a < b,
        SignedLessThanOrEqual => a <= b,
        SignedGreaterThan => a > b,
        SignedGreaterThanOrEqual => a >= b,
        UnsignedLessThan => (a as u64) < b as u64,
        UnsignedLessThanOrEqual => (a as u64) <= b as u64,
        UnsignedGreaterThan => a as u64 > b as u64,
        UnsignedGreaterThanOrEqual => a as u64 >= b as u64,
    })
}

impl Loops {
    pub fn mark_sync(&mut self, f: &Function) {
        // 在展开字节码之前标记入口，慢路径和内联路径都必须经过这里。
        self.sync_blocks
            .insert(f.current_block().expect("missing basic block"));
    }

    pub fn optimize(&mut self, f: &mut Function, versions: &[Value]) -> Vec<Function> {
        // 内联后一个方法可能包含多个独立循环。纯算术路径不移动任何内存访问。
        let mut edges = std::mem::take(&mut self.backedges);
        edges.retain(|&(_, edge)| self.fold_affine(f, edge).is_none());
        self.backedges = edges;
        if self.backedges.is_empty() {
            return Vec::new();
        }
        let dom = DominatorTree::new(f);
        // 分析完成前不改跳转。额外路径合计最多复制一个复杂循环的指令量。
        let mut selected = Vec::new();
        let mut covered = HashSet::new();
        let mut remaining = MAX_GUARDED_LOOP_VALUES;
        // 内联进来的慢分支也可能有循环。先找调用者自己的路径，找不到再看子方法。
        self.backedges.sort_by_key(|&(depth, _)| depth);
        for &(_, edge) in &self.backedges {
            if let Some(plan) = self.plan(f, edge, versions, &dom, None, true) {
                let tail = f.inst_block(edge).unwrap();
                // 调用后的恢复入口可能绕过循环头。保留原来的一条路径，不与其他循环组合。
                let natural = dom.dominates(plan.head, tail);
                if !natural && !selected.is_empty() {
                    continue;
                }
                if natural && self.backedges.len() > 1 {
                    // 从回跳点逆向走到循环头。嵌套循环和同一循环的多个回跳只选一条。
                    let mut blocks = HashSet::from([plan.head]);
                    let mut work = vec![tail];
                    while let Some(b) = work.pop() {
                        if blocks.insert(b) {
                            work.extend(&dom.predecessors[b]);
                        }
                    }
                    if !blocks.is_disjoint(&covered) {
                        continue;
                    }
                    if !selected.is_empty() {
                        if !plan.read_only_array || plan.steps.len() > remaining {
                            continue;
                        }
                        remaining -= plan.steps.len();
                    }
                    covered.extend(blocks);
                }
                // a == b || a.equals(b) 可能连续命中不同的分支。沿原控制流另找一条
                // 已内联 String.equals 的只读路径，保留中间的判空、类型检查和实际读取。
                let fallback = if plan.replacement {
                    self.plan(f, edge, versions, &dom, None, false)
                        .filter(|other| other.insertion)
                } else if plan.read_only_array
                    && plan.identity.is_some()
                    && !self.strings.is_empty()
                    && !plan.steps.iter().any(|s| matches!(s, Step::Equal(..)))
                {
                    self.plan(f, edge, versions, &dom, plan.identity, false)
                        .filter(|other| {
                            other.read_only_array
                                && other.steps.iter().any(|s| matches!(s, Step::Equal(..)))
                        })
                } else if plan.read_only_array
                    && plan.limit_retries
                    && plan.steps.len() <= SHORT_LOOP
                    && !self.cold_edges.is_empty()
                {
                    // 预热可能把很短的只读分支排除掉。若数据反转，允许它接手连续的简单迭代。
                    self.plan(f, edge, versions, &dom, None, false)
                        .filter(|short| {
                            short.read_only_array
                                && !short.limit_retries
                                && short.steps.len() < plan.steps.len()
                        })
                } else {
                    None
                };
                selected.push((edge, plan, fallback));
                if !natural || selected.len() == MAX_FAST_LOOPS {
                    break;
                }
            }
        }
        self.optimized = selected.len();
        let mut kernels = Vec::new();
        for (edge, plan, fallback) in selected {
            let index = (kernels.len() < MAX_KERNELS).then_some(kernels.len());
            let (retry, kernel) = plan.emit(f, edge, index, &mut self.deferred);
            kernels.extend(kernel);
            if let Some(other) = fallback {
                other.emit(f, retry, None, &mut self.deferred);
            }
        }
        kernels
    }

    // 找到从循环头回到跳转点的最短路径，优先选顺序执行的分支。限制编译时间和代码大小。
    fn path(
        &self,
        f: &Function,
        head: Block,
        tail: Block,
        excluded: Option<(Block, usize)>,
        prefer_hot: bool,
    ) -> Option<Vec<(Block, usize)>> {
        let mut queue = VecDeque::from([head]);
        let mut from = HashMap::new();
        while let Some(b) = queue.pop_front() {
            // 不跨同步操作复用普通读写。调用者在循环外发布结果不影响内联的循环。
            if self.sync_blocks.contains(&b) {
                continue;
            }
            if b == tail {
                let mut path = vec![(tail, 0)];
                let mut at = tail;
                while at != head {
                    let (prev, side) = from[&at];
                    path.push((prev, side));
                    at = prev;
                }
                path.reverse();
                return Some(path);
            }
            if from.len() > 192 {
                return None;
            }
            let Some(exits) = branches(f, b) else {
                continue;
            };
            if f.block_insts(b).any(|i| {
                let op = f.insts[i].op;
                !matches!(op, Op::Jump | Op::Brif | Op::AtomicStore)
                    && !computation(op)
                    && !self.final_reads.contains(&i)
            }) {
                continue;
            }
            // 另一条路径只接受新键。查空位和插入由同一个内建提供，跳过覆盖分支。
            if !prefer_hot {
                if let Some(site) = self.inserts.get(&f.last_inst(b)?) {
                    if site.hit != head && !from.contains_key(&site.hit) {
                        from.insert(site.hit, (b, 0));
                        queue.push_back(site.hit);
                    }
                    continue;
                }
            }
            let dest = |i: usize| exits[i].block;
            let mut order = [0, 1];
            if exits.len() == 2 && Some(dest(1)) == f.next_block(b) {
                order.reverse();
            }
            for &side in &order[..exits.len()] {
                // 新增键时 put 返回 null。常量折叠已排除非空分支时，允许走空引用边。
                let known_null =
                    !prefer_hot && !self.inserts.is_empty() && excluded == Some((b, 1 - side));
                if excluded == Some((b, side))
                    || (!known_null && self.null_edges.get(&b) == Some(&side))
                    || (prefer_hot && self.cold_edges.get(&b) == Some(&side))
                {
                    continue;
                }
                let next = dest(side);
                if next != head && !from.contains_key(&next) && !self.misses.contains(&next) {
                    from.insert(next, (b, side));
                    queue.push_back(next);
                }
            }
        }
        None
    }

    fn plan(
        &self,
        f: &Function,
        edge: Inst,
        versions: &[Value],
        dom: &DominatorTree,
        excluded: Option<(Block, usize)>,
        prefer_hot: bool,
    ) -> Option<Plan> {
        let tail = f.inst_block(edge)?;
        let jump = &branches(f, tail)?[0];
        let head = jump.block;
        let params = f.block_params(head);
        let path = self.path(f, head, tail, excluded, prefer_hot)?;
        let mut aliases: HashMap<_, _> = params.iter().map(|&v| (v, v)).collect();
        let mut version = None;
        let mut known = HashMap::new();
        let mut expressions = HashMap::new();
        let mut steps = Vec::new();
        let mut stores = Vec::new();
        let mut write = None;
        let mut insert_table = None;
        let mut replace = None;
        let mut reads = HashSet::new();
        let mut forwarded = false;
        let mut next = Vec::new();
        let mut acquire = HashSet::new();
        let mut chain: Option<Scan> = None;
        let mut identity = None;
        'path: for &(block, side) in &path {
            // 消去路径中间的块参数。循环外的值在原入口和新入口都必须可用。
            let resolve = |v, map: &HashMap<Value, Value>| {
                if let Some(&source) = map.get(&v) {
                    return Some(source);
                }
                let owner = match f.value_def(v) {
                    ValueDef::Result(i) => f.inst_block(i)?,
                    ValueDef::Param(b) => b,
                };
                (dom.dominates(owner, head)
                    && dom.dominates(owner, tail)
                    && !path.iter().any(|&(b, _)| b == owner))
                .then_some(v)
            };
            for inst in f.block_insts(block) {
                if steps.len() >= 512 {
                    return None;
                }
                use Op::*;
                let op = f.insts[inst].op;
                let args = f
                    .inst_args(inst)
                    .iter()
                    .map(|&v| resolve(v, &aliases))
                    .collect::<Option<Vec<_>>>()?;
                match op {
                    Jump => (),
                    Brif => {
                        if !prefer_hot {
                            if let Some(mut site) = self.inserts.get(&inst).copied() {
                                if insert_table.is_some() || chain.is_some() || side != 0 {
                                    return None;
                                }
                                for arg in &mut site.input {
                                    *arg = resolve(*arg, &aliases)?;
                                }
                                // 新增的返回值为 null，扫描链表后的预算由 search 给出。
                                aliases.extend(
                                    f.block_params(site.hit)
                                        .iter()
                                        .copied()
                                        .zip([site.output[1], resolve(site.null, &aliases)?]),
                                );
                                insert_table = Some(resolve(site.table, &aliases)?);
                                steps.push(Step::Search(Box::new(site)));
                                continue 'path;
                            }
                        }
                        if let Some(scan) = chain {
                            if scan.branch == inst {
                                if (side == 0) == scan.advance_if {
                                    return None;
                                }
                                steps.push(Step::Advance(
                                    args[0],
                                    scan.advance_if,
                                    resolve(scan.ptr, &aliases)?,
                                    scan.offset,
                                ));
                                chain = None;
                                continue;
                            }
                        }
                        if let Some(&[a, b]) = self.strings.get(&inst).filter(|_| side == 0) {
                            steps.push(Step::Equal(
                                args[0],
                                resolve(a, &aliases)?,
                                resolve(b, &aliases)?,
                            ));
                            continue;
                        }
                        if self.identity.get(&inst) == Some(&side) {
                            identity = Some((block, side));
                        }
                        let taken = side == 0;
                        match known.insert(args[0], taken) {
                            Some(previous) if previous != taken => {
                                // 短路径和内联实参矛盾。排除这条边再找一次，避免枚举所有组合。
                                if excluded.is_some() {
                                    return None;
                                }
                                return self.plan(
                                    f,
                                    edge,
                                    versions,
                                    dom,
                                    Some((block, side)),
                                    prefer_hot,
                                );
                            }
                            Some(_) => (),
                            None => steps.push(Step::Guard(args[0], taken)),
                        }
                    }
                    Select if known.contains_key(&args[0]) => {
                        let value = if known[&args[0]] { args[1] } else { args[2] };
                        aliases.insert(f.first_result(inst), value);
                    }
                    AtomicStore if self.replacements.contains_key(&inst) => {
                        if replace.is_some() {
                            return None;
                        }
                        replace = Some((inst, self.replacements[&inst], args[0], args[1]));
                    }
                    AtomicStore if self.int_fields.contains_key(&inst) => {
                        let pos = self.int_fields[&inst];
                        // 只接纳单次覆盖写。先读后写或还可能命中局部对象缓存时保留原循环。
                        if write.is_some()
                            || reads.contains(&pos)
                            || !self.misses.is_empty()
                            || !self.private.is_empty()
                        {
                            return None;
                        }
                        write = Some((inst, pos, args[0], args[1]));
                    }
                    AtomicStore => {
                        let same = resolve(*self.private.get(&inst)?, &aliases)?;
                        known.insert(same, true);
                        steps.push(Step::Guard(same, true));
                        stores.push((inst, args[0], args[1]));
                    }
                    _ if computation(op) || self.final_reads.contains(&inst) => {
                        let result = f.first_result(inst);
                        if op == StartBit
                            && self.links.contains(&args[1])
                            && aliases.contains_key(&args[1])
                        {
                            acquire.insert(f.value_def(args[1]).inst()?);
                            // 同一轮内通过已检查的引用槽读出，原起始位分支只需判空。
                            aliases.insert(result, args[1]);
                            continue;
                        }
                        if op == Icmp(IntCC::UnsignedLessThanOrEqual)
                            && f.reference_bounds.contains(&result)
                            && self.links.contains(&args[0])
                            && aliases.contains_key(&args[0])
                        {
                            known.insert(result, true);
                        }
                        // 提交前只允许继续读数组。后续字段读取可能依赖刚更新的值。
                        if (replace.is_some() || insert_table.is_some())
                            && matches!(op, AtomicLoad | Load(_, Memory::Java))
                        {
                            let &array = self.array_reads.get(&result)?;
                            // 反射可把 HashMap.table 暴露为 Object[]，不能提前读出插入前的桶。
                            if let Some(table) = insert_table {
                                steps.push(Step::Distinct(table, resolve(array, &aliases)?));
                            }
                        }
                        // 沿选定路径还原实参后，内联产生的重复寻址和检查才会显现。
                        // 仅在本轮复用；普通字段、数组元素和整个起始位图字仍逐次读取。
                        if matches!(
                            op,
                            Iconst(_)
                                | Iadd
                                | Ishl
                                | Ushr
                                | Uextend
                                | Icmp(_)
                                | Load(_, Memory::ReadOnly)
                                | StartBit
                        ) {
                            let key = (
                                op,
                                f.value_type(result),
                                args.first().copied(),
                                args.get(1).copied(),
                            );
                            if let Some(&old) = expressions.get(&key) {
                                if op != StartBit || known.get(&old) == Some(&true) {
                                    aliases.insert(result, old);
                                    continue;
                                }
                            }
                            expressions.insert(key, result);
                        }
                        if let Op::Icmp(cond) = f.insts[inst].op {
                            if let Some(value) = constant_comparison(f, cond, &args) {
                                known.insert(result, value);
                            }
                        }
                        if let Some(&pos) = self
                            .int_fields
                            .get(&inst)
                            .filter(|_| matches!(op, AtomicLoad | Load(_, Memory::Java)))
                        {
                            reads.insert(pos);
                            if let Some((_, field, value, ptr)) = write {
                                if field == pos {
                                    // LDAR 的地址已包含偏移，普通 LDR 则把字段偏移放在指令里。
                                    let offset = match op {
                                        Load(off, _) => off,
                                        _ => 0,
                                    };
                                    steps.push(Step::SameAddress(ptr, args[0], offset));
                                    aliases.insert(result, value);
                                    forwarded = true;
                                    continue;
                                }
                            }
                        }
                        if versions.contains(&result) && version.is_none() {
                            version = Some((inst, args[0]));
                        }
                        aliases.insert(result, result);
                        steps.push(Step::Compute(inst, args));
                    }
                    // 包括调用、分配、共享写入、同步和可能抛异常的运算。
                    _ => return None,
                }
            }
            let call = &branches(f, block)?[side];
            next = call
                .args
                .iter()
                .map(|&v| resolve(v, &aliases))
                .collect::<Option<Vec<_>>>()?;
            let target = call.block;
            aliases.extend(
                f.block_params(target)
                    .iter()
                    .copied()
                    .zip(next.iter().copied()),
            );
            if let Some(&scan) = self.chains.get(&target).filter(|_| target != head) {
                if chain.is_some() {
                    return None;
                }
                let params = [scan.cursor, scan.fuel];
                let args = [*aliases.get(&scan.cursor)?, *aliases.get(&scan.fuel)?];
                steps.push(Step::Chain(params, args));
                aliases.extend(params.map(|v| (v, v)));
                chain = Some(scan);
            }
        }

        // 回边传回原值的参数是不变量。依赖游标、累加器或执行预算的计算必须逐轮执行。
        let mut changing: HashSet<_> = params
            .iter()
            .zip(&next)
            .filter_map(|(&p, &n)| (p != n).then_some(p))
            .collect();

        if chain.is_some() || (insert_table.is_some() && replace.is_some()) {
            return None;
        }
        let table = replace.map(|(_, table, _, _)| table).or(insert_table);
        let mut lifted = 0;
        let mut varying_loads = 0;
        let mut indexed = false;
        for step in &steps {
            if let Step::Search(site) = step {
                changing.extend(site.output);
            }
            if let Step::Chain(params, _) = step {
                if !stores.is_empty() || write.is_some() {
                    return None;
                }
                changing.extend(params);
            }
            if let Step::Compute(i, args) = step {
                let load = matches!(
                    f.insts[*i].op,
                    Op::AtomicLoad | Op::Load(_, Memory::Java) | Op::StartBit
                );
                // 覆盖节点值不会改变已验证的桶数组。其他可变槽即使地址不变也逐轮读，
                // GC 状态也必须逐轮检查。
                let mutable = table.is_some_and(|table| {
                    matches!(f.insts[*i].op, Op::AtomicLoad | Op::Load(_, Memory::Java))
                        && f.first_result(*i) != table
                });
                if mutable
                    || f.insts[*i].op == Op::GcFlag
                    || args.iter().any(|v| changing.contains(v))
                {
                    let value = f.first_result(*i);
                    changing.insert(value);
                    varying_loads += usize::from(load);
                    indexed |= self.array_reads.contains_key(&value);
                } else if load || matches!(f.insts[*i].op, Op::Load(_, Memory::ReadOnly)) {
                    // 堆基址、起始位图和容量也能提到循环外，链式遍历不依赖数组下标。
                    lifted += 1;
                }
            }
        }
        if table.is_some() {
            if write.is_some()
                || !stores.is_empty()
                || version.is_some()
                || !self.final_reads.is_empty()
            {
                return None;
            }
            if let Some((inst, _, val, ptr)) = replace {
                steps.push(Step::Write(inst, val, ptr));
            }
        }
        if let Some((inst, _, val, ptr)) = write {
            // 版本变化需要整段回滚，不能与已经逐轮提交的写入混用。
            // 同偏移的读取必须实际命中同一地址，且读写地址均为本轮循环不变量。
            if version.is_some() || !self.final_reads.is_empty() || !forwarded {
                return None;
            }
            if steps.iter().any(|s| {
                matches!(s, Step::SameAddress(a, b, _) if changing.contains(a) || changing.contains(b))
            }) {
                return None;
            }
            // 直到本轮所有检查成功才提交。失败分支可以从本轮开头重试，不重放写入。
            steps.push(Step::Write(inst, val, ptr));
        }
        // 数组头可能已在循环外，逐项读取的短循环仍能合并下标检查、跳过冷分支。
        let read_only = stores.is_empty() && write.is_none() && table.is_none();
        // 含同步操作的方法只放开只读路径。延迟写回仍沿用原来的限制。
        if !read_only && !self.sync_blocks.is_empty() {
            return None;
        }
        let read_only_array = indexed && version.is_none() && read_only;
        // 查找和覆盖都包含多次类型检查。限制失败重试后允许更长的路径。
        let limit_retries = varying_loads > 1;
        let budget = if (read_only || table.is_some()) && limit_retries {
            MAX_GUARDED_LOOP_VALUES
        } else {
            SHORT_LOOP
        };
        if changing.len() > budget {
            return None;
        }
        if !read_only_array && stores.is_empty() && (varying_loads == 0 || lifted < 3) {
            return None;
        }
        // 延迟写回的地址必须始终指向同一实例的同一字段。
        if stores.iter().any(|(_, _, ptr)| changing.contains(ptr))
            || version.is_some_and(|(_, ptr)| changing.contains(&ptr))
        {
            return None;
        }
        let start = jump.args.clone();
        Some(Plan {
            acquire,
            identity,
            // 只读一个变化值的短路径，维护失败计数可能比直接再试更贵。
            limit_retries,
            replacement: replace.is_some(),
            insertion: insert_table.is_some(),
            read_only_array,
            version,
            head,
            steps,
            changing,
            stores,
            next,
            start,
        })
    }
}

enum Step {
    Search(Box<Insert>),
    Distinct(Value, Value),
    Chain([Value; 2], [Value; 2]),
    Advance(Value, bool, Value, i32),
    Equal(Value, Value, Value),
    Compute(Inst, Vec<Value>),
    Guard(Value, bool),
    Range(Value, Value),
    SameAddress(Value, Value, i32),
    Write(Inst, Value, Value),
}

struct Plan {
    acquire: HashSet<Inst>,
    identity: Option<(Block, usize)>,
    limit_retries: bool,
    replacement: bool,
    insertion: bool,
    read_only_array: bool,
    version: Option<(Inst, Value)>,
    head: Block,
    steps: Vec<Step>,
    changing: HashSet<Value>,
    stores: Vec<(Inst, Value, Value)>,
    next: Vec<Value>,
    start: Vec<Value>,
}

fn block(f: &mut Function) -> Block {
    let b = f.create_block();
    f.switch_to_block(b);
    b
}

fn copy(f: &mut Function, at: Block, inst: Inst, args: impl Iterator<Item = Value>) -> Inst {
    let op = f.insts[inst].op;
    let types = f.result_types(inst);
    f.at_bottom(at).emit(op, &args.collect::<Vec<_>>(), &types)
}

type Values = HashMap<Value, Value>;

// 循环外定义的值可以直接引用。其余值使用复制后的寄存器。
fn mapped(values: &Values, v: Value) -> Value {
    values.get(&v).copied().unwrap_or(v)
}

fn limit_retries(f: &mut Function, edge: Inst, first: Block, retry: Block) -> (Variable, Value) {
    // 只在原循环回跳时尝试。连续失败后降低尝试频率，数据变化时仍有机会恢复。
    // 计数放在当前调用的栈上，线程间不共享，快速路径的重复轮次不读写它。
    const MISS_LIMIT: i64 = 8;
    const PROBE_INTERVAL: i64 = 16;
    let misses = f.declare_var(I32);
    let entry = f.entry_block().unwrap();
    let init = f.at_first_inst(entry);
    let zero = init.iconst(I32, 0);
    init.def_var(misses, zero);
    let cur = f.at_inst(edge);
    let count = cur.use_var(misses);
    let normal = cur.icmp_imm(IntCC::UnsignedLessThan, count, MISS_LIMIT);
    let remainder = cur.band_imm(count, PROBE_INTERVAL - 1);
    let probe = cur.icmp_imm(IntCC::Equal, remainder, 0);
    let attempt = cur.bor(normal, probe);
    f.redirect(edge, Some((attempt, retry)), first);
    let cur = f.at_bottom(retry);
    let failed = cur.iadd_imm(count, 1);
    cur.def_var(misses, failed);
    (misses, zero)
}

impl Plan {
    // 返回首轮失败时的回跳。它携带原始参数，尚未提交任何写入，可接一条只读备选路径。
    fn emit(
        mut self,
        f: &mut Function,
        edge: Inst,
        outline: Option<usize>,
        deferred: &mut Deferred,
    ) -> (Inst, Option<Function>) {
        // 删除起始位检查时，由引用槽本身承担 acquire。复制循环前统一处理。
        for &inst in &self.acquire {
            debug_assert!(matches!(
                f.insts[inst].op,
                Op::Load(0, Memory::Java) | Op::AtomicLoad
            ));
            f.insts[inst].op = Op::AtomicLoad;
        }
        let params = f.block_params(self.head).to_vec();
        let mut values: Values = params
            .iter()
            .copied()
            .zip(self.start.iter().copied())
            .collect();
        let first = block(f);
        let retry = block(f);
        f.set_cold_block(retry);

        let counter = if self.insertion {
            f.redirect(edge, None, first);
            None
        } else if self.replacement {
            // 连续插入时不要反复试探更新路径。首个参数是已有的回跳预算，避免另设栈计数器。
            let skip = f.at_inst(edge).band_imm(self.start[0], 31);
            let node = &mut f.insts[edge];
            node.op = Op::Brif;
            node.args = vec![skip];
            node.edges.push(BlockCall {
                block: first,
                args: vec![],
            });
            None
        } else if self.limit_retries {
            Some(limit_retries(f, edge, first, retry))
        } else {
            f.redirect(edge, None, first);
            None
        };
        let original = &self.start;
        let retry_edge = f.at_bottom(retry).jump(self.head, original);

        // 快速路径的首轮严格按原顺序执行。只有通过所有检查才能复用本轮的不变量。
        let end = self.iteration(f, first, retry, &mut values, deferred);
        if let Some((misses, zero)) = counter {
            f.at_bottom(end).def_var(misses, zero);
        }
        let steps = std::mem::take(&mut self.steps);
        self.steps = bounds::simplify(f, end, steps, &values, &self.changing);
        if let Some(index) =
            outline.filter(|_| self.read_only_array && self.steps.len() <= SHORT_LOOP)
        {
            if let Some(kernel) = self.outline(f, end, &values, index) {
                return (retry_edge, Some(kernel));
            }
        }
        let repeat = block(f);
        let exit = block(f);
        f.set_cold_block(exit);
        let mut carried = Vec::new();
        let mut inputs = Vec::new();
        for (&param, &next) in params.iter().zip(&self.next) {
            // 每次都传入同一个循环外的值时，直接沿用首轮值，避免回跳时反复写栈。
            if self.changing.contains(&param)
                && (values[&param] != next || values.contains_key(&next))
            {
                let ty = f.value_type(param);
                let reg = f.append_block_param(repeat, ty);
                inputs.push((param, reg));
                carried.push(next);
            }
        }
        // 上次写入的值往往就是本轮游标，尽量复用已有的循环参数。
        let mut writes = Vec::new();
        for &(inst, value, ptr) in &self.stores {
            let last = match carried.iter().position(|&v| v == value) {
                Some(i) => f.block_params(repeat)[i],
                None => {
                    carried.push(value);
                    let ty = f.value_type(value);
                    f.append_block_param(repeat, ty)
                }
            };
            writes.push((inst, last, mapped(&values, ptr)));
        }
        let back = |f: &mut Function, at, values: &Values| {
            let args: Vec<_> = carried.iter().map(|&v| mapped(values, v)).collect();
            f.at_bottom(at).jump(repeat, &args);
        };
        back(f, end, &values);
        values.extend(inputs);

        // 当前轮失败时只提交之前完整执行的轮次，不能把失败处之前的自增再执行一次。
        let commit = self.validate_version(f, exit, retry, &values);
        for (inst, last, ptr) in writes {
            copy(f, commit, inst, [last, ptr].into_iter());
        }
        let args: Vec<_> = params.iter().map(|p| values[p]).collect();
        f.at_bottom(commit).jump(self.head, &args);
        let mut end = self.iteration(f, repeat, exit, &mut values, deferred);
        // 只展开短的只读路径。第二轮直接用第一轮算出的值，仍逐轮检查边界和暂停请求。
        if self.read_only_array && self.steps.len() <= SHORT_LOOP {
            // 先同时取出所有新值，避免交换两个局部变量时覆盖旧值。
            let next: Vec<_> = self.next.iter().map(|&v| mapped(&values, v)).collect();
            values.extend(params.iter().copied().zip(next));
            // 第二轮失败时第一轮已完成，从第二轮开头走原代码。
            let fail = block(f);
            f.set_cold_block(fail);
            let args: Vec<_> = params.iter().map(|p| values[p]).collect();
            f.at_bottom(fail).jump(self.head, &args);
            end = self.iteration(f, end, fail, &mut values, deferred);
        }
        back(f, end, &values);
        (retry_edge, None)
    }

    // 类定义版本只增不减。若别的线程在此期间定义了类，丢弃寄存器中的结果，按原路径重试。
    fn validate_version(
        &self,
        f: &mut Function,
        exit: Block,
        retry: Block,
        values: &Values,
    ) -> Block {
        let Some((load, ptr)) = self.version else {
            return exit;
        };
        let before = values[&f.first_result(load)];
        let read = copy(f, exit, load, [mapped(values, ptr)].into_iter());
        let after = f.first_result(read);
        let commit = block(f);
        let cur = f.at_bottom(exit);
        let same = cur.icmp(IntCC::Equal, before, after);
        cur.brif(same, commit, &[], retry, &[]);
        commit
    }

    fn iteration(
        &self,
        f: &mut Function,
        mut at: Block,
        fail: Block,
        values: &mut Values,
        deferred: &mut Deferred,
    ) -> Block {
        let mut chain = None;
        let mut insertion = None;
        for step in &self.steps {
            let (test, yes) = match step {
                Step::Compute(i, args) => {
                    let new = copy(f, at, *i, args.iter().map(|&v| mapped(values, v)));
                    values.insert(f.first_result(*i), f.first_result(new));
                    continue;
                }
                Step::Chain(params, args) => {
                    let scan = block(f);
                    f.at_bottom(at)
                        .jump(scan, &args.map(|arg| mapped(values, arg)));
                    for &v in params {
                        values.insert(v, f.append_block_param(scan, I32));
                    }
                    chain = Some((scan, values[&params[1]]));
                    at = scan;
                    continue;
                }
                Step::Advance(test, advance_if, ptr, offset) => {
                    // 只有读链接字段的分支可以直接回跳。预算耗尽或遇到其他检查失败时重走原路径。
                    let (scan, fuel) = chain.take().unwrap();
                    let advance = block(f);
                    let matched = block(f);
                    let (yes, no) = if *advance_if {
                        (advance, matched)
                    } else {
                        (matched, advance)
                    };
                    f.at_bottom(at)
                        .brif(mapped(values, *test), yes, &[], no, &[]);
                    let link = f
                        .at_bottom(advance)
                        .iadd_imm(mapped(values, *ptr), i64::from(*offset));
                    let next = f.load(I32, Memory::Java, link, 0);
                    let left = f.iadd_imm(fuel, -1);
                    f.brif(left, scan, &[next, left], fail, &[]);
                    at = matched;
                    continue;
                }
                Step::Search(site) => {
                    let pass = block(f);
                    let mut site = **site;
                    site.input = site.input.map(|v| mapped(values, v));
                    for p in &mut site.output {
                        let param = f.append_block_param(pass, f.value_type(*p));
                        values.insert(*p, param);
                        *p = param;
                    }
                    insertion = Some((site, at, pass));
                    at = pass;
                    continue;
                }
                Step::Distinct(a, b) => (
                    f.at_bottom(at)
                        .icmp(IntCC::NotEqual, mapped(values, *a), mapped(values, *b)),
                    true,
                ),
                Step::Equal(test, a, b) => {
                    let pass = block(f);
                    let start = f.create_block();
                    f.at_bottom(at)
                        .brif(mapped(values, *test), pass, &[], start, &[]);
                    deferred.comparisons.push(StringCompare {
                        start,
                        left: mapped(values, *a),
                        right: mapped(values, *b),
                        pass,
                        fail,
                    });
                    at = pass;
                    continue;
                }
                Step::Guard(v, yes) => (mapped(values, *v), *yes),
                Step::SameAddress(a, b, offset) => {
                    let cur = f.at_bottom(at);
                    let read = cur.iadd_imm(mapped(values, *b), i64::from(*offset));
                    (cur.icmp(IntCC::Equal, mapped(values, *a), read), true)
                }
                Step::Write(inst, value, ptr) => {
                    copy(
                        f,
                        at,
                        *inst,
                        [mapped(values, *value), mapped(values, *ptr)].into_iter(),
                    );
                    continue;
                }
                Step::Range(index, limit) => {
                    let cur = f.at_bottom(at);
                    (
                        cur.icmp(IntCC::UnsignedLessThan, mapped(values, *index), *limit),
                        true,
                    )
                }
            };
            let cont = block(f);
            let (t, e) = if yes { (cont, fail) } else { (fail, cont) };
            f.at_bottom(at).brif(test, t, &[], e, &[]);
            at = cont;
        }
        // 最后一步才允许分配并写入。每轮至多一处插入，失败边仍指向本轮起点。
        if let Some((site, search, vacant)) = insertion {
            let done = block(f);
            deferred.inserts.push(PendingInsert {
                site,
                search,
                vacant,
                commit: at,
                done,
                fail,
            });
            return done;
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_only_the_checked_bit_and_immutable_header() {
        let mut f = Function::new();
        let [entry, head, fail, tail] = std::array::from_fn(|_| block(&mut f));
        let base = f.append_block_param(entry, I64);
        let ptr = f.append_block_param(head, I64);
        f.at_bottom(entry).jump(head, &[base]);
        let zero = f.at_bottom(fail).iconst(I32, 0);
        f.return_(&[zero]);
        let mut loops = Loops::default();
        let mut current = head;
        let splits = f.at_bottom(head).result(Op::GcFlag, &[base], I32);
        for bit in [1, 1, 2] {
            let pass = block(&mut f);
            let cur = f.at_bottom(current);
            let id = cur.iconst(I32, bit);
            let live = cur.start_bit(ptr, id);
            cur.brif(live, pass, &[], fail, &[]);
            let cur = f.at_bottom(pass);
            cur.load(I32, Memory::ReadOnly, ptr, 0);
            cur.load(I32, Memory::Java, ptr, 4);
            let field = cur.iadd_imm(ptr, 4);
            loops.array_reads.insert(cur.atomic_load(I32, field), ptr);
            current = pass;
        }
        f.at_bottom(current).jump(tail, &[]);
        let next = f.at_bottom(tail).iadd_imm(ptr, 8);
        let edge = f.jump(head, &[next]);
        let dom = DominatorTree::new(&f);
        let plan = loops.plan(&f, edge, &[], &dom, None, true).unwrap();
        let count = |op| {
            plan.steps
                .iter()
                .filter(|step| matches!(step, Step::Compute(i, _) if f.insts[*i].op == op))
                .count()
        };
        assert!(plan.changing.contains(&splits));
        assert_eq!(count(Op::StartBit), 2);
        assert_eq!(count(Op::Load(0, Memory::ReadOnly)), 1);
        assert_eq!(count(Op::AtomicLoad), 3);
        assert_eq!(count(Op::Load(4, Memory::Java)), 3);
    }

    #[test]
    fn only_reuse_reads_on_paths_without_synchronization() {
        let mut f = Function::new();
        let [entry, head, body, tail] = std::array::from_fn(|_| block(&mut f));
        let ptr = f.append_block_param(head, I64);
        let start = f.at_bottom(entry).iconst(I64, 32);
        f.at_bottom(entry).jump(head, &[start]);
        f.at_bottom(head).jump(body, &[]);
        let element = f.at_bottom(body).atomic_load(I32, ptr);
        f.at_bottom(body).jump(tail, &[]);
        let next = f.at_bottom(tail).iadd_imm(ptr, 4);
        let edge = f.at_bottom(tail).jump(head, &[next]);
        let mut loops = Loops::default();
        loops.array_reads.insert(element, ptr);
        loops.backedges.push((1, edge));
        let dom = DominatorTree::new(&f);
        for b in [head, body, tail] {
            loops.mark_sync(f.at_bottom(b));
            assert!(loops.plan(&f, edge, &[], &dom, None, true).is_none());
            loops.sync_blocks.clear();
        }
        loops.mark_sync(f.at_bottom(entry));
        let blocks = f.blocks.len();
        loops.optimize(&mut f, &[]);
        assert!(f.blocks.len() > blocks);
    }

    #[test]
    fn inlined_constant_rules_out_the_shortcut() {
        // 较短的分支跳过偏移计算，但内联时传入的参数始终为零。
        let mut f = Function::new();
        let [entry, head, test, longer, tail] = std::array::from_fn(|_| block(&mut f));
        let ptr = f.append_block_param(head, I64);
        let flag = f.append_block_param(test, I32);
        let address = f.append_block_param(tail, I64);
        let cur = f.at_bottom(entry);
        let base = cur.iconst(I64, 32);
        cur.jump(head, &[base]);
        let cur = cur.at_bottom(head);
        let arg = cur.iconst(I32, 0);
        cur.jump(test, &[arg]);
        let cur = cur.at_bottom(test);
        let zero = cur.iconst(I32, 0);
        let yes = cur.icmp(IntCC::Equal, flag, zero);
        cur.brif(yes, longer, &[], tail, &[ptr]);
        let cur = cur.at_bottom(longer);
        let offset = cur.iadd_imm(ptr, 4);
        cur.jump(tail, &[offset]);
        let cur = cur.at_bottom(tail);
        let element = cur.atomic_load(I32, address);
        let next = cur.iadd_imm(ptr, 8);
        let edge = cur.jump(head, &[next]);

        let dom = DominatorTree::new(&f);
        let mut loops = Loops::default();
        loops.array_reads.insert(element, ptr);
        let plan = loops.plan(&f, edge, &[], &dom, None, true).unwrap();
        assert!(!plan.limit_retries);
        assert!(plan.steps.iter().any(|s| matches!(s, Step::Compute(i, args)
            if f.first_result(*i) == element && args == &[offset])));
        assert!(!plan.steps.iter().any(|s| matches!(s, Step::Guard(..))));

        // 再增加一次随游标变化的读取，才值得记录失败次数。
        f.at_inst(edge).atomic_load(I32, ptr);
        assert!(
            loops
                .plan(&f, edge, &[], &dom, None, true)
                .unwrap()
                .limit_retries
        );

        // 没有可用的备选路径时，交给下一条循环。
        loops.misses.push(longer);
        assert!(loops.plan(&f, edge, &[], &dom, None, true).is_none());
    }
}
