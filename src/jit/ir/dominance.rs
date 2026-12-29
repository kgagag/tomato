//! 如果进入 B 的所有路径都必须经过 A，那么 A 支配 B。
//! 按逆后序求直接支配者，循环中的回边会在下一轮参与求交。
use super::*;

pub struct DominatorTree {
    pub order: Vec<Block>,
    pub predecessors: Vec<Vec<Block>>,
    parent: Vec<Block>,
}
impl DominatorTree {
    pub fn new(f: &Function) -> Self {
        let mut seen = vec![false; f.blocks.len()];
        let mut predecessors = vec![vec![]; seen.len()];
        let mut order = Vec::new();
        let mut walk = vec![(f.entry_block().unwrap(), false)];
        while let Some((b, done)) = walk.pop() {
            if done {
                order.push(b);
                continue;
            }
            if std::mem::replace(&mut seen[b], true) {
                continue;
            }
            walk.push((b, true));
            if let Some(i) = f.last_inst(b) {
                // 先遍历冷分支，逆后序布局时优先让热分支顺序落下。
                let edges = &f.insts[i].edges;
                let reverse = edges.len() == 2 && f.blocks[edges[0].block].cold;
                for n in 0..edges.len() {
                    let edge = &edges[if reverse { 1 - n } else { n }];
                    predecessors[edge.block].push(b);
                    walk.push((edge.block, false));
                }
            }
        }
        order.reverse();
        let mut rank = vec![usize::MAX; seen.len()];
        for (i, &b) in order.iter().enumerate() {
            rank[b] = i;
        }
        let mut parent = vec![usize::MAX; seen.len()];
        parent[order[0]] = order[0];
        loop {
            let mut changed = false;
            for &b in &order[1..] {
                let mut preds = predecessors[b]
                    .iter()
                    .copied()
                    .filter(|&p| parent[p] != usize::MAX);
                let mut a = preds.next().unwrap();
                for mut p in preds {
                    while p != a {
                        if rank[p] > rank[a] {
                            p = parent[p];
                        } else {
                            a = parent[a];
                        }
                    }
                }
                if parent[b] != a {
                    parent[b] = a;
                    changed = true
                }
            }
            if !changed {
                break;
            }
        }
        Self {
            order,
            parent,
            predecessors,
        }
    }
    pub fn dominates(&self, a: Block, mut b: Block) -> bool {
        while b != a {
            let p = self.parent[b];
            if p == b || p == usize::MAX {
                return false;
            }
            b = p;
        }
        true
    }
    pub fn dominates_inst(&self, f: &Function, a: Inst, b: Inst) -> bool {
        let (Some(x), Some(y)) = (f.inst_block(a), f.inst_block(b)) else {
            return false;
        };
        if x != y {
            return self.dominates(x, y);
        }
        f.block_insts(x).find(|&i| i == a || i == b) == Some(a)
    }
}
