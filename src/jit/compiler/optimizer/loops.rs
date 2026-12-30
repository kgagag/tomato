//! 把一条可在提交写入前重试的循环路径分成首轮和后续轮次。
//! 首轮按原顺序检查并读取不变量。后续轮次复用它们，遇到分支变化就从本轮开头重走原代码。
mod affine;
mod analysis;
mod bounds;
mod emit;
mod kernel;
#[cfg(test)]
mod tests;

use super::hashmap::Insert;
use crate::jit::ir::{Type::*, *};
use std::collections::{HashMap, HashSet, VecDeque};

const MAX_FAST_LOOPS: usize = 3;
const MAX_KERNELS: usize = 2;
const SHORT_LOOP: usize = 64;
const MAX_GUARDED_LOOP_VALUES: usize = 160;

// 扫描循环只有游标和安全点预算随回跳改变，其余局部变量沿用入口的值。
#[derive(Clone, Copy)]
pub(in crate::jit::compiler) struct Scan {
    pub cursor: Value,
    pub fuel: Value,
    pub branch: Inst,
    pub advance_if: bool,
    pub ptr: Value,
    pub offset: i32,
}

// 优化路径只复制引用相等的一侧。引用不同时的内容比较在循环生成后补齐。
pub(in crate::jit::compiler) struct StringCompare {
    pub start: Block,
    pub left: Value,
    pub right: Value,
    pub pass: Block,
    pub fail: Block,
}

#[derive(Default)]
pub(in crate::jit::compiler) struct Deferred {
    pub comparisons: Vec<StringCompare>,
    pub inserts: Vec<PendingInsert>,
}

pub(in crate::jit::compiler) struct PendingInsert {
    pub site: Insert,
    pub search: Block,
    pub vacant: Block,
    pub commit: Block,
    pub done: Block,
    pub fail: Block,
}

#[derive(Default)]
pub(in crate::jit::compiler) struct Loops {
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
