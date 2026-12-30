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
