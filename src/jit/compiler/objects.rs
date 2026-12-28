//! 以 Java 对象引用对应的 SSA 值为键。地址只在原机器码路径内有效，
//! 把引用传给其他调用、分支参数或恢复槽都视为逃逸。
use super::*;
use cranelift_codegen::{
    dominator_tree::DominatorTree,
    flowgraph::ControlFlowGraph,
    ir::{Function, Inst, Opcode},
};

pub(super) struct Allocation {
    pub receiver: Receiver,
    pub call: Inst,
    pub fields: Vec<(u32, Inst)>,
}

impl Allocation {
    // 每一次字段寻址都必须来自该 new 的偏移。无法识别的地址使用保留整个对象。
    pub fn record(&mut self, f: &Function, ptr: Value, offset: u32, inst: Inst) {
        if f.dfg.value_def(ptr).inst().is_some_and(|i| {
            f.dfg.insts[i].opcode() == Opcode::Iadd
                && f.dfg.inst_args(i).get(1) == Some(&self.receiver.offset)
        }) {
            self.fields.push((offset, inst));
        }
    }

    // 仅替换全宽、每个字段只有一次静态写入并支配所有读取的对象。
    // 先检查整个对象，再统一改写，不能在分析中途删除部分写入。
    fn plan(&self, f: &Function, dom: &DominatorTree) -> Option<Vec<(Inst, Value)>> {
        let mut stores = HashMap::new();
        for &(field, inst) in &self.fields {
            match f.dfg.insts[inst].opcode() {
                Opcode::AtomicStore => {
                    if stores.insert(field, inst).is_some() {
                        return None;
                    }
                }
                Opcode::AtomicLoad => (),
                _ => return None,
            }
        }
        let mut replacements = vec![];
        for &(field, inst) in &self.fields {
            if f.dfg.insts[inst].opcode() == Opcode::AtomicLoad {
                let store = *stores.get(&field)?;
                let v = f.dfg.inst_args(store)[0];
                if !dom.dominates(store, inst, &f.layout)
                    || f.dfg.value_type(v) != f.dfg.value_type(f.dfg.first_result(inst))
                {
                    return None;
                }
                replacements.push((inst, v));
            }
        }
        Some(replacements)
    }
}

pub(super) fn eliminate(
    f: &mut Function,
    objects: &HashMap<Value, Allocation>,
    classes: &crate::runtime::classes::Classes,
) -> usize {
    if objects.is_empty() {
        return 0;
    }
    let mut uses = vec![0usize; f.dfg.num_values()];
    for block in f.layout.blocks() {
        for inst in f.layout.block_insts(block) {
            for value in f.dfg.inst_values(inst) {
                uses[f.dfg.resolve_aliases(value).as_u32() as usize] += 1;
            }
        }
    }
    let mut dom = None;
    let mut eliminated = 0;
    for object in objects.values() {
        let this = object.receiver;
        // id 只有分配成功检查这一次使用。解码后的偏移只允许进入已登记字段的地址计算。
        if uses[this.id.as_u32() as usize] != 1
            || uses[this.offset.as_u32() as usize] != object.fields.len()
            || classes[this.class as usize].has_finalizer
        {
            continue;
        }
        let tree = dom.get_or_insert_with(|| {
            DominatorTree::with_function(f, &ControlFlowGraph::with_function(f))
        });
        let Some(loads) = object.plan(f, tree) else {
            continue;
        };
        for (load, v) in loads {
            f.replace(load).bor(v, v);
        }
        for &(_, inst) in &object.fields {
            if f.dfg.insts[inst].opcode() == Opcode::AtomicStore {
                f.layout.remove_inst(inst);
            }
        }
        // id 只用于非零检查。保留原 CFG，交给后端折叠成功分支和无用的寻址。
        f.replace(object.call).iconst(I64, 1);
        eliminated += 1;
    }
    eliminated
}
