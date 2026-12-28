//! 把一条可在提交写入前重试的循环路径分成首轮和后续轮次。
//! 首轮按原顺序检查并读取不变量。后续轮次复用它们，遇到分支变化就从本轮开头重走原代码。
mod bounds;
mod kernel;

use cranelift_codegen::{
    cursor::{Cursor, FuncCursor},
    dominator_tree::DominatorTree,
    flowgraph::ControlFlowGraph,
    ir::{
        condcodes::IntCC, types::I32, Block, BlockArg, BlockCall, Function, Inst, InstBuilder,
        InstructionData, Opcode, StackSlot, StackSlotData, StackSlotKind, Value, ValueDef,
    },
};
use cranelift_jit::JITModule;
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) type Kernel = (cranelift_module::FuncId, Box<cranelift_codegen::Context>);

const SHORT_LOOP: usize = 64;

#[derive(Default)]
pub(super) struct Loops {
    pub backedges: Vec<(usize, Inst)>, // 内联深度和回跳
    pub array_reads: HashSet<Value>,
    pub has_volatile: bool,
    pub final_reads: HashSet<Inst>, // 已初始化类的非 volatile 静态 final 基本类型读取
    pub null_edges: HashMap<Block, usize>,
    pub cold_edges: HashMap<Block, usize>,
    pub int_fields: HashMap<Inst, u32>, // 普通 int 实例字段的读写位置
    pub private: HashMap<Inst, Value>,  // 写入点 -> 是否仍是未逃逸的新对象
    pub misses: Vec<Block>,             // 从堆重读跟踪字段或直接返回 null 的分支
}

fn branches(f: &Function, block: Block) -> Option<&[BlockCall]> {
    let inst = f.layout.last_inst(block)?;
    match &f.dfg.insts[inst] {
        InstructionData::Jump { destination, .. } => Some(std::slice::from_ref(destination)),
        InstructionData::Brif { blocks, .. } => Some(blocks),
        _ => None,
    }
}

// 在找路径时就跳过不能复制的指令，避免较短的慢路径挤掉可优化的路径。
fn computation(op: Opcode) -> bool {
    use Opcode::*;
    matches!(
        op,
        Iconst
            | Icmp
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
            | Load
            | AtomicLoad
    )
}

fn integer(f: &Function, v: Value) -> Option<i64> {
    let ValueDef::Result(inst, _) = f.dfg.value_def(v) else {
        return None;
    };
    match f.dfg.insts[inst] {
        InstructionData::UnaryImm {
            opcode: Opcode::Iconst,
            imm,
        } => Some(
            imm.sign_extend_from_width(f.dfg.value_type(v).bits())
                .bits(),
        ),
        _ => None,
    }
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
    pub fn optimize(
        &mut self,
        f: &mut Function,
        versions: &[Value],
        module: &mut JITModule,
    ) -> Option<Kernel> {
        if self.has_volatile || self.backedges.is_empty() {
            return None;
        }
        let dom = DominatorTree::with_function(f, &ControlFlowGraph::with_function(f));
        // 内联进来的慢分支也可能有循环。先找调用者自己的路径，找不到再看子方法。
        self.backedges.sort_by_key(|&(depth, _)| depth);
        for &(_, edge) in &self.backedges {
            if let Some(plan) = self.plan(f, edge, versions, &dom, None, true) {
                // 预热可能把很短的只读分支排除掉。若数据反转，允许它接手连续的简单迭代。
                let fallback = if plan.read_only_array
                    && plan.limit_retries
                    && plan.steps.len() <= SHORT_LOOP
                    && !self.cold_edges.is_empty()
                {
                    self.plan(f, edge, versions, &dom, None, false)
                        .filter(|short| {
                            short.read_only_array
                                && !short.limit_retries
                                && short.steps.len() < plan.steps.len()
                        })
                } else {
                    None
                };
                let (retry, kernel) = plan.emit(f, edge, module);
                if let Some(short) = fallback {
                    short.emit(f, retry, module);
                }
                return kernel;
            }
        }
        None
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
            if f.layout.block_insts(b).any(|i| {
                let op = f.dfg.insts[i].opcode();
                !matches!(op, Opcode::Jump | Opcode::Brif | Opcode::AtomicStore)
                    && !computation(op)
                    && !self.final_reads.contains(&i)
            }) {
                continue;
            }
            let dest = |i: usize| exits[i].block(&f.dfg.value_lists);
            let mut order = [0, 1];
            if exits.len() == 2 && Some(dest(1)) == f.layout.next_block(b) {
                order.reverse();
            }
            for &side in &order[..exits.len()] {
                // 空引用和预热时很少执行的分支仍由原循环处理。
                if excluded == Some((b, side))
                    || self.null_edges.get(&b) == Some(&side)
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
        let tail = f.layout.inst_block(edge)?;
        let jump = branches(f, tail)?[0];
        let head = jump.block(&f.dfg.value_lists);
        let params = f.dfg.block_params(head);
        let path = self.path(f, head, tail, excluded, prefer_hot)?;
        let mut aliases: HashMap<_, _> = params.iter().map(|&v| (v, v)).collect();
        let mut version = None;
        let mut known = HashMap::new();
        let mut steps = Vec::new();
        let mut stores = Vec::new();
        let mut write = None;
        let mut reads = HashSet::new();
        let mut forwarded = false;
        let mut next = Vec::new();
        for &(block, side) in &path {
            // 消去路径中间的块参数。循环外的值在原入口和新入口都必须可用。
            let resolve = |v, map: &HashMap<Value, Value>| {
                let v = f.dfg.resolve_aliases(v);
                if let Some(&source) = map.get(&v) {
                    return Some(source);
                }
                let owner = match f.dfg.value_def(v) {
                    ValueDef::Result(i, _) => f.layout.inst_block(i)?,
                    ValueDef::Param(b, _) => b,
                    _ => return None,
                };
                (dom.dominates(owner, head, &f.layout)
                    && dom.dominates(owner, tail, &f.layout)
                    && !path.iter().any(|&(b, _)| b == owner))
                .then_some(v)
            };
            for inst in f.layout.block_insts(block) {
                if steps.len() >= 512 {
                    return None;
                }
                use Opcode::*;
                let op = f.dfg.insts[inst].opcode();
                let args = f
                    .dfg
                    .inst_args(inst)
                    .iter()
                    .map(|&v| resolve(v, &aliases))
                    .collect::<Option<Vec<_>>>()?;
                match op {
                    Jump => (),
                    Brif => {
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
                        aliases.insert(f.dfg.first_result(inst), value);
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
                        let result = f.dfg.first_result(inst);
                        if let InstructionData::IntCompare { cond, .. } = f.dfg.insts[inst] {
                            if let Some(value) = constant_comparison(f, cond, &args) {
                                known.insert(result, value);
                            }
                        }
                        if let Some(&pos) = self.int_fields.get(&inst).filter(|_| op == AtomicLoad)
                        {
                            reads.insert(pos);
                            if let Some((_, field, value, ptr)) = write {
                                if field == pos {
                                    steps.push(Step::SameAddress(ptr, args[0]));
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
            let call = branches(f, block)?[side];
            next = call
                .args(&f.dfg.value_lists)
                .map(|a| match a {
                    BlockArg::Value(v) => resolve(v, &aliases),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            let target = call.block(&f.dfg.value_lists);
            aliases.extend(
                f.dfg
                    .block_params(target)
                    .iter()
                    .copied()
                    .zip(next.iter().copied()),
            );
        }

        // 回边传回原值的参数是不变量。依赖游标、累加器或执行预算的计算必须逐轮执行。
        let mut changing: HashSet<_> = params
            .iter()
            .zip(&next)
            .filter_map(|(&p, &n)| (p != n).then_some(p))
            .collect();

        let mut lifted = 0;
        let mut varying_loads = 0;
        let mut indexed = false;
        for step in &steps {
            if let Step::Compute(i, args) = step {
                let load = f.dfg.insts[*i].opcode() == Opcode::AtomicLoad;
                if args.iter().any(|v| changing.contains(v)) {
                    let value = f.dfg.first_result(*i);
                    changing.insert(value);
                    varying_loads += usize::from(load);
                    indexed |= self.array_reads.contains(&value);
                } else if load {
                    lifted += 1;
                }
            }
        }
        if let Some((inst, _, val, ptr)) = write {
            // 版本变化需要整段回滚，不能与已经逐轮提交的写入混用。
            // 同偏移的读取必须实际命中同一地址，且读写地址均为本轮循环不变量。
            if version.is_some() || !self.final_reads.is_empty() || !forwarded {
                return None;
            }
            if steps.iter().any(|s| {
                matches!(s, Step::SameAddress(a, b) if changing.contains(a) || changing.contains(b))
            }) {
                return None;
            }
            // 直到本轮所有检查成功才提交。失败分支可以从本轮开头重试，不重放写入。
            steps.push(Step::Write(inst, val, ptr));
        }
        // 数组头可能已在循环外，逐项读取的短循环仍能合并下标检查、跳过冷分支。
        let read_only_array = indexed && version.is_none() && stores.is_empty() && write.is_none();
        if !read_only_array && stores.is_empty() && (varying_loads == 0 || lifted < 3) {
            return None;
        }
        // 延迟写回的地址必须始终指向同一实例的同一字段。
        if stores.iter().any(|(_, _, ptr)| changing.contains(ptr))
            || version.is_some_and(|(_, ptr)| changing.contains(&ptr))
        {
            return None;
        }
        let start = jump
            .args(&f.dfg.value_lists)
            .map(|a| match a {
                BlockArg::Value(v) => Some(v),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Plan {
            // 只读一个变化值的短路径，维护失败计数可能比直接再试更贵。
            limit_retries: varying_loads > 1,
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
    Compute(Inst, Vec<Value>),
    Guard(Value, bool),
    Range(Value, Value),
    SameAddress(Value, Value),
    Write(Inst, Value, Value),
}

struct Plan {
    limit_retries: bool,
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
    let b = f.dfg.make_block();
    f.layout.append_block(b);
    b
}

fn copy(f: &mut Function, at: Block, inst: Inst, args: impl Iterator<Item = Value>) -> Inst {
    let new = f.dfg.clone_inst(inst);
    for (arg, value) in f.dfg.inst_args_mut(new).iter_mut().zip(args) {
        *arg = value;
    }
    f.layout.append_inst(new, at);
    new
}

type Values = HashMap<Value, Value>;

// 循环外定义的值可以直接引用。其余值使用复制后的寄存器。
fn mapped(values: &Values, v: Value) -> Value {
    values.get(&v).copied().unwrap_or(v)
}

fn limit_retries(f: &mut Function, edge: Inst, first: Block, retry: Block) -> (StackSlot, Value) {
    // 只在原循环回跳时尝试。连续失败后降低尝试频率，数据变化时仍有机会恢复。
    // 计数放在当前调用的栈上，线程间不共享，快速路径的重复轮次不读写它。
    const MISS_LIMIT: i64 = 8;
    const PROBE_INTERVAL: i64 = 16;
    let misses = f.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 4, 2));
    let entry = f.layout.entry_block().unwrap();
    let mut init = FuncCursor::new(f).at_first_inst(entry);
    let zero = init.ins().iconst(I32, 0);
    init.ins().stack_store(zero, misses, 0);
    let mut cur = FuncCursor::new(f).at_inst(edge);
    let count = cur.ins().stack_load(I32, misses, 0);
    let normal = cur
        .ins()
        .icmp_imm(IntCC::UnsignedLessThan, count, MISS_LIMIT);
    let remainder = cur.ins().band_imm(count, PROBE_INTERVAL - 1);
    let probe = cur.ins().icmp_imm(IntCC::Equal, remainder, 0);
    let attempt = cur.ins().bor(normal, probe);
    f.replace(edge).brif(attempt, first, &[], retry, &[]);
    let mut cur = FuncCursor::new(f).at_bottom(retry);
    let failed = cur.ins().iadd_imm(count, 1);
    cur.ins().stack_store(failed, misses, 0);
    (misses, zero)
}

impl Plan {
    // 返回首轮失败时的回跳。它携带原始参数，尚未提交任何写入，可接一条只读备选路径。
    fn emit(
        mut self,
        f: &mut Function,
        edge: Inst,
        module: &mut JITModule,
    ) -> (Inst, Option<Kernel>) {
        let params = f.dfg.block_params(self.head).to_vec();
        let mut values: Values = params
            .iter()
            .copied()
            .zip(self.start.iter().copied())
            .collect();
        let first = block(f);
        let repeat = block(f);
        let retry = block(f);
        let exit = block(f);
        f.layout.set_cold(retry);
        f.layout.set_cold(exit);

        let counter = if self.limit_retries {
            Some(limit_retries(f, edge, first, retry))
        } else {
            f.replace(edge).jump(first, &[]);
            None
        };
        let original: Vec<_> = self.start.iter().copied().map(BlockArg::Value).collect();
        let retry_edge = FuncCursor::new(f)
            .at_bottom(retry)
            .ins()
            .jump(self.head, &original);

        // 快速路径的首轮严格按原顺序执行。只有通过所有检查才能复用本轮的不变量。
        let end = self.iteration(f, first, retry, &mut values);
        if let Some((misses, zero)) = counter {
            FuncCursor::new(f)
                .at_bottom(end)
                .ins()
                .stack_store(zero, misses, 0);
        }
        let steps = std::mem::take(&mut self.steps);
        self.steps = bounds::simplify(f, end, steps, &values, &self.changing);
        // x86-64 可用的整数寄存器少。把只读热循环单独编译，冷分支需要的值留在调用方。
        if cfg!(target_arch = "x86_64")
            && self.limit_retries
            && self.read_only_array
            && self.steps.len() <= SHORT_LOOP
        {
            if let Some(kernel) = self.outline(f, end, &values, module) {
                f.layout.remove_block(repeat);
                f.layout.remove_block(exit);
                return (retry_edge, Some(kernel));
            }
        }
        let mut carried = Vec::new();
        let mut inputs = Vec::new();
        for (&param, &next) in params.iter().zip(&self.next) {
            if self.changing.contains(&param) {
                let ty = f.dfg.value_type(param);
                let reg = f.dfg.append_block_param(repeat, ty);
                inputs.push((param, reg));
                carried.push(next);
            }
        }
        // 上次写入的值往往就是本轮游标，尽量复用已有的循环参数。
        let mut writes = Vec::new();
        for &(inst, value, ptr) in &self.stores {
            let last = match carried.iter().position(|&v| v == value) {
                Some(i) => f.dfg.block_params(repeat)[i],
                None => {
                    carried.push(value);
                    let ty = f.dfg.value_type(value);
                    f.dfg.append_block_param(repeat, ty)
                }
            };
            writes.push((inst, last, mapped(&values, ptr)));
        }
        let back = |f: &mut Function, at, values: &Values| {
            let args: Vec<_> = carried.iter().map(|&v| mapped(values, v).into()).collect();
            FuncCursor::new(f).at_bottom(at).ins().jump(repeat, &args);
        };
        back(f, end, &values);
        values.extend(inputs);

        // 当前轮失败时只提交之前完整执行的轮次，不能把失败处之前的自增再执行一次。
        let commit = self.validate_version(f, exit, retry, &values);
        for (inst, last, ptr) in writes {
            copy(f, commit, inst, [last, ptr].into_iter());
        }
        let args: Vec<_> = params.iter().map(|p| values[p].into()).collect();
        FuncCursor::new(f)
            .at_bottom(commit)
            .ins()
            .jump(self.head, &args);
        let mut end = self.iteration(f, repeat, exit, &mut values);
        // 只展开短的只读路径。第二轮直接用第一轮算出的值，仍逐轮检查边界和暂停请求。
        if self.read_only_array && self.steps.len() <= SHORT_LOOP {
            // 先同时取出所有新值，避免交换两个局部变量时覆盖旧值。
            let next: Vec<_> = self.next.iter().map(|&v| mapped(&values, v)).collect();
            values.extend(params.iter().copied().zip(next));
            // 第二轮失败时第一轮已完成，从第二轮开头走原代码。
            let fail = block(f);
            f.layout.set_cold(fail);
            let args: Vec<_> = params.iter().map(|p| values[p].into()).collect();
            FuncCursor::new(f)
                .at_bottom(fail)
                .ins()
                .jump(self.head, &args);
            end = self.iteration(f, end, fail, &mut values);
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
        let before = values[&f.dfg.first_result(load)];
        let read = copy(f, exit, load, [mapped(values, ptr)].into_iter());
        let after = f.dfg.first_result(read);
        let commit = block(f);
        let mut cur = FuncCursor::new(f).at_bottom(exit);
        let same = cur.ins().icmp(IntCC::Equal, before, after);
        cur.ins().brif(same, commit, &[], retry, &[]);
        commit
    }

    fn iteration(
        &self,
        f: &mut Function,
        mut at: Block,
        fail: Block,
        values: &mut Values,
    ) -> Block {
        for step in &self.steps {
            let (test, yes) = match step {
                Step::Compute(i, args) => {
                    let new = copy(f, at, *i, args.iter().map(|&v| mapped(values, v)));
                    values.insert(f.dfg.first_result(*i), f.dfg.first_result(new));
                    continue;
                }
                Step::Guard(v, yes) => (mapped(values, *v), *yes),
                Step::SameAddress(a, b) => {
                    let mut cur = FuncCursor::new(f).at_bottom(at);
                    (
                        cur.ins()
                            .icmp(IntCC::Equal, mapped(values, *a), mapped(values, *b)),
                        true,
                    )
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
                    let mut cur = FuncCursor::new(f).at_bottom(at);
                    (
                        cur.ins()
                            .icmp(IntCC::UnsignedLessThan, mapped(values, *index), *limit),
                        true,
                    )
                }
            };
            let cont = block(f);
            let (t, e) = if yes { (cont, fail) } else { (fail, cont) };
            FuncCursor::new(f)
                .at_bottom(at)
                .ins()
                .brif(test, t, &[], e, &[]);
            at = cont;
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cranelift_codegen::ir::{types::I64, MemFlagsData};

    #[test]
    fn inlined_constant_rules_out_the_shortcut() {
        // 较短的分支跳过偏移计算，但内联时传入的参数始终为零。
        let mut f = Function::new();
        let [entry, head, test, longer, tail] = std::array::from_fn(|_| block(&mut f));
        let ptr = f.dfg.append_block_param(head, I64);
        let flag = f.dfg.append_block_param(test, I32);
        let address = f.dfg.append_block_param(tail, I64);
        let mut cur = FuncCursor::new(&mut f).at_bottom(entry);
        let base = cur.ins().iconst(I64, 32);
        cur.ins().jump(head, &[base.into()]);
        let mut cur = cur.at_bottom(head);
        let arg = cur.ins().iconst(I32, 0);
        cur.ins().jump(test, &[arg.into()]);
        let mut cur = cur.at_bottom(test);
        let zero = cur.ins().iconst(I32, 0);
        let yes = cur.ins().icmp(IntCC::Equal, flag, zero);
        cur.ins().brif(yes, longer, &[], tail, &[ptr.into()]);
        let mut cur = cur.at_bottom(longer);
        let offset = cur.ins().iadd_imm(ptr, 4);
        cur.ins().jump(tail, &[offset.into()]);
        let mut cur = cur.at_bottom(tail);
        let element = cur.ins().atomic_load(I32, MemFlagsData::new(), address);
        let next = cur.ins().iadd_imm(ptr, 8);
        let edge = cur.ins().jump(head, &[next.into()]);

        let dom = DominatorTree::with_function(&f, &ControlFlowGraph::with_function(&f));
        let mut loops = Loops::default();
        loops.array_reads.insert(element);
        let plan = loops.plan(&f, edge, &[], &dom, None, true).unwrap();
        assert!(!plan.limit_retries);
        assert!(plan.steps.iter().any(|s| matches!(s, Step::Compute(i, args)
            if f.dfg.first_result(*i) == element && args == &[offset])));
        assert!(!plan.steps.iter().any(|s| matches!(s, Step::Guard(..))));

        // 再增加一次随游标变化的读取，才值得记录失败次数。
        FuncCursor::new(&mut f)
            .at_inst(edge)
            .ins()
            .atomic_load(I32, MemFlagsData::new(), ptr);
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
