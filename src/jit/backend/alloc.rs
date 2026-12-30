//! 线性扫描寄存器分配。跨调用的值只能用被调用方保存的寄存器或栈槽。
//! 两个后端共享区间分析和栈槽分配，具体寄存器和传参区由目标决定。
use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Reg(u32),
    Fp(u32),      // 仅存放不跨调用的浮点值。v0、v1 留作临时寄存器。
    Stack(usize), // 相对 sp 的 8 字节槽号
    Imm(u64),
    Flags(Inst), // 比较结果只供紧邻的条件跳转使用
    Unused,
}
pub struct Allocation {
    pub order: Vec<Block>,
    pub places: Vec<Place>,
    pub locals: usize,
    pub saved: Vec<u32>,
    pub frame: usize,
    #[cfg(not(target_arch = "x86_64"))]
    pub calls: bool,
}

struct Interval {
    start: usize,
    end: usize,
    owner: Block,
    uses: usize,
    crosses: bool,
}

impl Allocation {
    #[cfg(any(test, not(target_arch = "x86_64")))]
    pub fn new(f: &Function) -> Result<Self, &'static str> {
        #[cfg(target_arch = "x86_64")]
        let slots = |op, n| x86_64::abi::Abi::default().for_call(op).slots(n);
        #[cfg(not(target_arch = "x86_64"))]
        let slots = |_, n: usize| n.saturating_sub(8);
        Self::with_slots(f, slots)
    }

    pub fn with_slots(
        f: &Function,
        stack_slots: impl Fn(Op, usize) -> usize,
    ) -> Result<Self, &'static str> {
        let tree = DominatorTree::new(f);
        let mut ranges: Vec<_> = (0..f.num_values())
            .map(|_| Interval {
                start: 0,
                end: 0,
                owner: usize::MAX,
                uses: 0,
                crosses: false,
            })
            .collect();
        let mut ends = vec![0; f.blocks.len()];
        let mut last_call = vec![0; f.blocks.len()];
        let mut outgoing = 0;
        // x0..x3 用于临时运算，按实际传参和指令需求借用空闲的 x4..x7。
        #[cfg(not(target_arch = "x86_64"))]
        let mut reserved = f.params.len().max(4);
        let mut pos = 0;
        // 块参数在同一时刻定义。普通指令先读输入，再写结果。
        for &b in &tree.order {
            pos += 1;
            for &v in f.block_params(b) {
                ranges[v].start = pos;
                ranges[v].owner = b;
            }
            for i in f.block_insts(b) {
                pos += 1;
                let node = &f.insts[i];
                for &v in &node.results {
                    ranges[v].start = pos;
                    ranges[v].owner = b;
                }
                #[cfg(not(target_arch = "x86_64"))]
                if node.op == Op::Return {
                    reserved = reserved.max(node.args.len());
                }
                if matches!(node.op, Op::Call(_) | Op::Indirect | Op::JavaCall) {
                    last_call[b] = pos;
                    let n = node.args.len()
                        - usize::from(matches!(node.op, Op::Indirect | Op::JavaCall));
                    #[cfg(not(target_arch = "x86_64"))]
                    {
                        reserved = reserved.max(n).max(node.results.len());
                    }
                    outgoing = outgoing.max(stack_slots(node.op, n));
                }
            }
            ends[b] = pos;
        }
        // 若在循环内使用外部值，必须一直保留到回跳。仅取最后一次文本使用会过早释放。
        let mut seen = vec![usize::MAX; f.blocks.len()];
        let mut work = Vec::new();
        let mut live_in = vec![Vec::new(); f.blocks.len()];
        pos = 0;
        for &b in &tree.order {
            pos += 1;
            let mut call = 0;
            let last = f.last_inst(b).ok_or("empty-block")?;
            for i in f.block_insts(b) {
                pos += 1;
                let node = &f.insts[i];
                if matches!(node.op, Op::Return | Op::Jump | Op::JumpTable | Op::Brif)
                    != (i == last)
                {
                    return Err("terminator");
                }
                for edge in &node.edges {
                    let params = f.block_params(edge.block);
                    if params.len() != edge.args.len()
                        || params
                            .iter()
                            .zip(&edge.args)
                            .any(|(&a, &b)| f.value_type(a) != f.value_type(b))
                    {
                        return Err("branch-arguments");
                    }
                }
                for v in node.inputs() {
                    let r = &mut ranges[v];
                    if r.start == 0 || r.start >= pos || !tree.dominates(r.owner, b) {
                        return Err("undefined-value");
                    }
                    r.uses += 1;
                    r.end = r.end.max(pos);
                    r.crosses |= call > r.start;
                    if b != r.owner && f.constant(v).is_none() {
                        work.push((v, b));
                    }
                }
                if matches!(node.op, Op::Call(_) | Op::Indirect | Op::JavaCall) {
                    call = pos;
                }
            }
        }
        // 同一个值的所有使用点一起回溯，每个块只访问一次。
        work.sort_unstable();
        while let Some((v, b)) = work.pop() {
            if seen[b] == v {
                continue;
            }
            seen[b] = v;
            live_in[b].push(v);
            let r = &mut ranges[v];
            for &p in &tree.predecessors[b] {
                r.end = r.end.max(ends[p]);
                r.crosses |= last_call[p] > r.start;
                if p != r.owner {
                    work.push((v, p));
                }
            }
        }
        let mut places = vec![Place::Unused; f.num_values()];
        for &b in &tree.order {
            let mut tail = f.block_insts(b).rev();
            let (Some(branch), Some(cmp)) = (tail.next(), tail.next()) else {
                continue;
            };
            let br = &f.insts[branch];
            if br.op == Op::Brif && matches!(f.insts[cmp].op, Op::Icmp(_) | Op::Fcmp(_)) {
                let test = br.args[0];
                if ranges[test].uses == 1 && f.insts[cmp].results == [test] {
                    places[test] = Place::Flags(cmp);
                }
            }
        }
        let mut live = Vec::new();
        for (v, r) in ranges.iter().enumerate() {
            if r.end == 0 || matches!(places[v], Place::Flags(_)) {
                continue;
            }
            if let Some(n) = f.constant(v) {
                let mask = u64::MAX >> (64 - f.value_type(v).bits());
                places[v] = Place::Imm(n as u64 & mask);
            } else {
                live.push(v)
            }
        }
        live.sort_by_key(|&v| ranges[v].start);
        let mut owners = [None::<usize>; 29];
        let mut used = [false; 29];
        #[cfg(target_arch = "x86_64")]
        const FP: (usize, usize) = (2, 4); // xmm0/1 作中转，Win64 的 xmm6..15 需要保存。
        #[cfg(not(target_arch = "x86_64"))]
        const FP: (usize, usize) = (16, 16);
        let mut fp = [None::<usize>; FP.1];
        // 只给实际进入这个块的值保留寄存器，互斥分支可以复用同一个寄存器。
        let mut local_end = vec![0; f.num_values()];
        let mut current = usize::MAX;
        for &v in &live {
            let r = &ranges[v];
            let b = r.owner;
            if b != current {
                current = b;
                owners.fill(None);
                fp.fill(None);
                for &incoming in &live_in[b] {
                    if let Place::Reg(n) = places[incoming] {
                        debug_assert!(owners[n as usize].is_none());
                        owners[n as usize] = Some(incoming);
                    } else if let Place::Fp(n) = places[incoming] {
                        debug_assert!(fp[n as usize - FP.0].is_none());
                        fp[n as usize - FP.0] = Some(incoming);
                    }
                }
                let mut at = ends[b];
                for i in f.block_insts(b).rev() {
                    for input in f.insts[i].inputs() {
                        local_end[input] = local_end[input].max(at);
                    }
                    at -= 1;
                }
                let last = f.last_inst(b).ok_or("empty-block")?;
                for edge in &f.insts[last].edges {
                    for &out in &live_in[edge.block] {
                        local_end[out] = ends[b];
                    }
                }
            }
            let crosses = r.crosses;
            // 浮点寄存器不足，或值要跨过调用时，仍按原始位走整数分配和溢出路径。
            if !crosses && matches!(f.value_type(v), F32 | F64) {
                if let Some(slot) = fp
                    .iter()
                    .position(|old| old.is_none_or(|x| local_end[x] <= r.start))
                {
                    fp[slot] = Some(v);
                    places[v] = Place::Fp((FP.0 + slot) as u32);
                    continue;
                }
            }
            #[cfg(target_arch = "x86_64")]
            let regs = [10, 11]
                .into_iter()
                .filter(|_| !crosses)
                .chain([3, 5, 12, 13, 14, 15]);
            #[cfg(not(target_arch = "x86_64"))]
            let regs = (9..=15)
                .chain(reserved..8)
                .filter(|_| !crosses)
                .chain(19..=28);
            // 寄存器满时，优先保留更早用完的值。
            let mut best = None;
            let mut latest = r.end;
            for n in regs {
                let Some(old) = owners[n] else {
                    best = Some(n);
                    break;
                };
                let end = ranges[old].end;
                if local_end[old] <= r.start {
                    best = Some(n);
                    break;
                }
                // 多次使用的基址被换出会导致循环反复读栈。跨调用时还要保留被调用方保存的寄存器。
                if end > latest
                    && (ranges[old].uses == 1 || (!crosses && ranges[old].uses <= 4 * r.uses))
                {
                    best = Some(n);
                    latest = end;
                }
            }
            if let Some(n) = best {
                if let Some(old) = owners[n].replace(v) {
                    if local_end[old] > r.start {
                        places[old] = Place::Unused;
                    }
                }
                used[n] = true;
                places[v] = Place::Reg(n as u32);
            }
        }

        // 被换出的值从定义处就要放在栈上，按原始起点统一分配，避免栈槽重叠。
        let mut active = BinaryHeap::new();
        let mut slots = outgoing + f.variables.len();
        for v in live {
            if places[v] != Place::Unused {
                continue;
            }
            let r = &ranges[v];
            let slot = match active.peek() {
                Some(&Reverse((end, slot))) if end < r.start => {
                    active.pop();
                    slot
                }
                _ => {
                    slots += 1;
                    slots - 1
                }
            };
            places[v] = Place::Stack(slot);
            active.push(Reverse((r.end, slot)));
        }
        #[cfg(target_arch = "x86_64")]
        let saved: Vec<_> = [3, 5, 12, 13, 14, 15]
            .into_iter()
            .filter(|&n| used[n as usize])
            .collect();
        #[cfg(not(target_arch = "x86_64"))]
        let saved: Vec<_> = (19..=28).filter(|&n| used[n as usize]).collect();
        let calls = !cfg!(target_arch = "x86_64") && last_call.iter().any(|&pos| pos != 0);
        let frame = ((slots + saved.len() + if calls { 2 } else { 0 }) * 8).next_multiple_of(16);
        if frame > 16384 || f.params.len() > 512 {
            return Err("native-frame-size");
        }
        Ok(Self {
            order: tree.order,
            places,
            locals: outgoing,
            saved,
            frame,
            #[cfg(not(target_arch = "x86_64"))]
            calls,
        })
    }
}
