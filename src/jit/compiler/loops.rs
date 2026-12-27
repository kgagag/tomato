//! 把一条可在提交写入前重试的循环路径分成首轮和后续轮次。
//! 首轮按原顺序检查并读取不变量。后续轮次复用它们，遇到分支变化就从本轮开头重走原代码。
mod bounds;

use cranelift_codegen::{
    cursor::{Cursor, FuncCursor},
    dominator_tree::DominatorTree,
    flowgraph::ControlFlowGraph,
    ir::{
        condcodes::IntCC, Block, BlockArg, BlockCall, Function, Inst, InstBuilder, InstructionData,
        Opcode, Value, ValueDef,
    },
};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Default)]
pub(super) struct Loops {
    pub backedges: Vec<Inst>,
    pub has_volatile: bool,
    pub final_reads: HashSet<Inst>, // 已初始化类的非 volatile 静态 final 基本类型读取
    pub null_edges: HashMap<Block, usize>,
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

impl Loops {
    pub fn optimize(&self, f: &mut Function, versions: &[Value]) {
        if self.has_volatile || self.backedges.is_empty() {
            return;
        }
        let dom = DominatorTree::with_function(f, &ControlFlowGraph::with_function(f));
        for &edge in &self.backedges {
            if let Some(plan) = self.plan(f, edge, versions, &dom) {
                plan.emit(f, edge);
                break;
            }
        }
    }

    // 找到从循环头回到跳转点的最短路径，优先选顺序执行的分支。限制编译时间和代码大小。
    fn path(&self, f: &Function, head: Block, tail: Block) -> Option<Vec<(Block, usize)>> {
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
                // 空引用分支往往最短，却跳过真正的元素访问。仍由原循环处理空值。
                if self.null_edges.get(&b) == Some(&side) {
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
    ) -> Option<Plan> {
        let tail = f.layout.inst_block(edge)?;
        let jump = branches(f, tail)?[0];
        let head = jump.block(&f.dfg.value_lists);
        let params = f.dfg.block_params(head);
        let path = self.path(f, head, tail)?;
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
                        known.insert(args[0], side == 0);
                        steps.push(Step::Guard(args[0], side == 0));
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
        let mut reads_elements = false;
        for step in &steps {
            if let Step::Compute(i, args) = step {
                let load = f.dfg.insts[*i].opcode() == Opcode::AtomicLoad;
                if args.iter().any(|v| changing.contains(v)) {
                    changing.insert(f.dfg.first_result(*i));
                    reads_elements |= load;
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
        // 只读路径必须真的逐项读取。否则容易选中返回空值的短分支，每轮都检查失败。
        if stores.is_empty() && (!reads_elements || lifted < 3) {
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

impl Plan {
    fn emit(mut self, f: &mut Function, edge: Inst) {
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

        // 只改回跳。空循环和原来的第一轮不受影响，检查没通过就从原循环头继续。
        f.replace(edge).jump(first, &[]);
        let original: Vec<_> = self.start.iter().copied().map(BlockArg::Value).collect();
        FuncCursor::new(f)
            .at_bottom(retry)
            .ins()
            .jump(self.head, &original);

        // 快速路径的首轮严格按原顺序执行。只有通过所有检查才能复用本轮的不变量。
        let end = self.iteration(f, first, retry, &mut values);
        let steps = std::mem::take(&mut self.steps);
        self.steps = bounds::simplify(f, end, steps, &values, &self.changing);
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
        let end = self.iteration(f, repeat, exit, &mut values);
        back(f, end, &values);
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
