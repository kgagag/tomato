//! 以 Java 对象引用对应的 SSA 值为键。地址只在原机器码路径内有效，
//! 把引用传给其他调用、分支参数或恢复槽都视为逃逸。
use super::*;
pub(in crate::jit::compiler) struct Allocation {
    pub receiver: Receiver,
    pub call: Inst,
    pub fast: Option<(Inst, Block)>,
    pub fields: Vec<(u32, Inst)>,
}

impl Allocation {
    // 每一次字段寻址都必须来自该 new 的偏移。无法识别的地址使用保留整个对象。
    pub fn record(&mut self, f: &Function, ptr: Value, offset: u32, inst: Inst) {
        if f.value_def(ptr).inst().is_some_and(|i| {
            f.insts[i].op == Op::Iadd && f.inst_args(i).get(1) == Some(&self.receiver.offset)
        }) {
            self.fields.push((offset, inst));
        }
    }

    // 仅替换全宽、每个字段只有一次静态写入并支配所有读取的对象。
    // 先检查整个对象，再统一改写，不能在分析中途删除部分写入。
    fn plan(&self, f: &Function, dom: &DominatorTree) -> Option<Vec<(Inst, Value)>> {
        let mut stores = HashMap::new();
        for &(field, inst) in &self.fields {
            match f.insts[inst].op {
                Op::AtomicStore => {
                    if stores.insert(field, inst).is_some() {
                        return None;
                    }
                }
                Op::AtomicLoad => (),
                _ => return None,
            }
        }
        let mut replacements = vec![];
        for &(field, inst) in &self.fields {
            if f.insts[inst].op == Op::AtomicLoad {
                let store = *stores.get(&field)?;
                let v = f.inst_args(store)[0];
                if !dom.dominates_inst(f, store, inst)
                    || f.value_type(v) != f.value_type(f.first_result(inst))
                {
                    return None;
                }
                replacements.push((inst, v));
            }
        }
        Some(replacements)
    }
}

pub(in crate::jit::compiler) fn eliminate(
    f: &mut Function,
    objects: &HashMap<Value, Allocation>,
    classes: &crate::runtime::classes::Classes,
) -> usize {
    if objects.is_empty() {
        return 0;
    }
    let mut uses = vec![0usize; f.num_values()];
    for block in f.blocks() {
        for inst in f.block_insts(block) {
            for value in f.inst_values(inst) {
                uses[value] += 1;
            }
        }
    }
    let mut dom = None;
    let mut eliminated = 0;
    for object in objects.values() {
        let this = object.receiver;
        // id 只有分配成功检查这一次使用。解码后的偏移只允许进入已登记字段的地址计算。
        if uses[this.id] != 1
            || uses[this.offset] != object.fields.len()
            || classes[this.class as usize].has_finalizer
        {
            continue;
        }
        let tree = dom.get_or_insert_with(|| DominatorTree::new(f));
        let Some(loads) = object.plan(f, tree) else {
            continue;
        };
        for (load, v) in loads {
            f.rewrite(load, Op::Bor, &[v, v]);
        }
        for &(_, inst) in &object.fields {
            if f.insts[inst].op == Op::AtomicStore {
                f.remove_inst(inst);
            }
        }
        // id 只用于非零检查。保留原 CFG，交给后端折叠成功分支和无用的寻址。
        if let Some((enter, slow)) = object.fast {
            f.redirect(enter, None, slow);
        }
        f.rewrite(object.call, Op::Iconst(1), &[]);
        eliminated += 1;
    }
    eliminated
}
