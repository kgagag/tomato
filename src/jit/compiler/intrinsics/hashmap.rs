//! Java 8 HashMap 的普通链表。getNode 和 putVal 共用一次寻址和节点检查。
//! 插入、覆盖和扩容分开处理。需要用户回调或树节点逻辑时沿用原方法。
use super::*;
use crate::runtime::heap::{
    reference_array_tag, ARRAY_HEADER_SIZE, CLASS_SHIFT, OBJECT_HEADER_SIZE,
};

fn node_class(classes: &crate::runtime::classes::Classes) -> Option<&Class> {
    classes
        .iter()
        .find(|c| c.loader == Loader::Bootstrap && c.class_name == "java/util/HashMap$Node")
}

// Java 8 在已有 8 个节点的桶尾追加时会尝试树化。
const MAX_CHAIN_BEFORE_APPEND: i64 = 7;

// 单线程实验。只在即将把普通节点挂到链尾时检查树桶。
fn node_address(f: &mut Function, out: &Output, cur: Value, slow: Block) -> Value {
    out.check_contiguous(f, cur, slow);
    let start = tlab::decode(f, cur);
    out.address(f, start)
}

fn check_tail(f: &mut Function, ptr: Value, node: usize, slow: Block) {
    let tag = f.load(I32, Memory::ReadOnly, ptr, 0);
    let plain = f.icmp_imm(IntCC::Equal, tag, (node as i64) << CLASS_SHIFT);
    heap::check(f, plain, slow);
}

struct Write {
    value: Value,
    size: i32,
    changes: i32,
    threshold: i32,
    insert: Block,
}

pub(in crate::jit::compiler) fn access(
    f: &mut Function,
    out: &mut Output,
    args: &Registers,
    target: MethodIndex,
    join: Block,
    put: bool,
) -> Option<()> {
    let map = &out.classes[target.class_id as usize];
    let node = node_class(out.classes)?;
    let offset = |class: &Class, name: &str, desc: &str| {
        Some((OBJECT_HEADER_SIZE + heap::plain_offset(class, name, desc)?) as i32)
    };
    let table = offset(map, "table", "[Ljava/util/HashMap$Node;")?;
    let hash = offset(node, "hash", "I")?;
    let key = offset(node, "key", "Ljava/lang/Object;")?;
    let value = offset(node, "value", "Ljava/lang/Object;")?;
    let next = offset(node, "next", "Ljava/util/HashMap$Node;")?;
    let (id, wanted, query) = (args.get(0, Ref)?, args.get(1, Int)?, args.get(2, Ref)?);
    let write = if put {
        if !node.init.initialized() || !node.wide_offsets.is_empty() || node.has_finalizer {
            return None;
        }
        Some(Write {
            value: args.get(3, Ref)?,
            size: offset(map, "size", "I")?,
            changes: offset(map, "modCount", "I")?,
            threshold: offset(map, "threshold", "I")?,
            insert: f.create_block(),
        })
    } else {
        None
    };
    // HashMap.get 命中后只读 Node.value，复用刚检查过的节点地址。
    let get = out.parents.last().and_then(|parent| {
        if put || parent.target.class_id != target.class_id {
            return None;
        }
        let m = map.method_info.get(parent.target.method_id as usize)?;
        (m.method_name == "get" && m.descriptor == "(Ljava/lang/Object;)Ljava/lang/Object;")
            .then_some(parent.join)
    });
    let slow = f.create_block();
    let scan = f.create_block();
    let hit = f.create_block();
    let cur = f.append_block_param(scan, I32);
    let fuel = f.append_block_param(scan, I32);
    let start = tlab::decode(f, id);
    let owner = out.address(f, start);
    if let Some(w) = &write {
        // LinkedHashMap 和其他子类可能重写 newNode、afterNodeAccess 等钩子。
        let tag = f.load(I32, Memory::ReadOnly, owner, 0);
        let plain = f.icmp_imm(IntCC::Equal, tag, (map.id as i64) << CLASS_SHIFT);
        heap::check(f, plain, slow);
        let replace = f.icmp_imm(IntCC::Equal, args.get(4, Int)?, 0);
        heap::check(f, replace, slow);
        out.scalars.publish(f, w.value);
        out.scalars.publish(f, query);
    }
    // 普通路径不能重放分配。循环优化器单独处理新键，所有检查通过后才提交。
    if let Some(w) = &write {
        out.loops.misses.push(w.insert);
    }
    let array = f.load(I32, Memory::Java, owner, table);
    let ptr = out.pointer(f, array, slow);
    let tag = f.load(I32, Memory::ReadOnly, ptr, 0);
    let ok = f.icmp_imm(
        IntCC::Equal,
        tag,
        i64::from(reference_array_tag(node.id as u32)),
    );
    heap::check(f, ok, slow);
    let len = f.load(I32, Memory::ReadOnly, ptr, 4);
    heap::check(f, len, slow);
    let mask = f.iadd_imm(len, -1);
    let index = f.band(mask, wanted);
    let index = f.uextend(I64, index);
    let bytes = f.ishl_imm(index, 2);
    let data = f.iadd_imm(ptr, ARRAY_HEADER_SIZE as i64);
    let slot = f.iadd(data, bytes);
    let first = f.load(I32, Memory::Java, slot, 0);
    let scan_entry = if let Some(w) = &write {
        let zero = f.iconst(I32, 0);
        let depth = f.append_block_param(scan, I32);
        f.append_block_param(w.insert, I64);
        f.append_block_param(w.insert, I32);
        let branch = f.brif(
            first,
            scan,
            &[first, args.fuel, zero],
            w.insert,
            &[slot, args.fuel],
        );
        Some((depth, branch, zero))
    } else {
        f.jump(scan, &[first, args.fuel]);
        None
    };
    f.switch_to_block(scan);
    if put {
        // 复制后的覆盖循环也可能从链尾回跳到这里。
        heap::check(f, cur, slow);
    } else {
        out.loops.misses.push(hit);
        let inspect = f.create_block();
        f.brif(cur, inspect, &[], hit, &[]);
        f.switch_to_block(inspect);
    }
    let ptr = node_address(f, out, cur, slow);
    let stored = f.load(I32, Memory::Java, ptr, hash);
    let same = f.icmp(IntCC::Equal, stored, wanted);
    let compare = f.create_block();
    let advance = f.create_block();
    let branch = f.brif(same, compare, &[], advance, &[]);
    out.loops.chains.insert(
        scan,
        loops::Scan {
            cursor: cur,
            fuel,
            branch,
            advance_if: false,
            ptr,
            offset: next,
        },
    );
    f.switch_to_block(compare);
    let stored = f.load(I32, Memory::Java, ptr, key);
    let same = f.icmp(IntCC::Equal, stored, query);
    // 只有两个确切的 String 才能绕过虚调用。自定义键在首次 equals 之前回退。
    let matched = f.create_block();
    let equal = f.create_block();
    let branch = f.brif(same, matched, &[], equal, &[]);
    out.loops.strings.insert(branch, [query, stored]);
    f.switch_to_block(equal);
    intrinsics::short_string_equals(f, out, query, stored, matched, advance, slow);
    f.switch_to_block(matched);
    if let Some(w) = &write {
        let old = f.load(I32, Memory::Java, ptr, value);
        let dest = f.iadd_imm(ptr, value as i64);
        let replace = store_link(f, out, dest, w.value, None);
        out.loops.replacements.insert(replace, array);
        f.append_block_param(hit, I32);
        f.append_block_param(hit, I32);
        f.jump(hit, &[fuel, old]);
    } else if let Some(done) = get {
        let dest = f.iadd_imm(ptr, value as i64);
        let result = f.load(I32, Memory::Java, dest, 0);
        out.loops.links.insert(result);
        out.count_intrinsic(f, target, None);
        f.jump(done, &[fuel, result]);
    } else {
        f.jump(hit, &[]);
    }
    f.switch_to_block(advance);
    let link = f.iadd_imm(ptr, next as i64);
    let following = f.load(I32, Memory::Java, link, 0);
    let left = f.iadd_imm(fuel, -1);
    if let (Some(w), Some((depth, branch, zero))) = (&write, scan_entry) {
        heap::check(f, left, slow);
        let short = f.icmp_imm(IntCC::UnsignedLessThan, depth, MAX_CHAIN_BEFORE_APPEND);
        heap::check(f, short, slow);
        let count = f.iadd_imm(depth, 1);
        let tail = f.create_block();
        f.brif(following, scan, &[following, left, count], tail, &[]);
        f.switch_to_block(tail);
        check_tail(f, ptr, node.id, slow);
        f.jump(w.insert, &[link, left]);

        f.switch_to_block(w.insert);
        let dest = f.block_params(w.insert)[0];
        let remaining = f.block_params(w.insert)[1];
        let insert = Insert {
            hit,
            table: array,
            node: node.id,
            hash,
            key,
            value,
            next,
            size: w.size,
            changes: w.changes,
            threshold: w.threshold,
            input: [slot, first, args.fuel, owner, wanted, query, w.value],
            null: zero,
            output: [dest, remaining],
        };
        insert.commit(f, out, slow);
        out.loops.inserts.insert(branch, insert);
        f.jump(hit, &[remaining, zero]);
    } else {
        f.brif(left, scan, &[following, left], slow, &[]);
    }
    f.switch_to_block(hit);
    out.count_intrinsic(f, target, None);
    if put {
        let result = f.block_params(hit).to_vec();
        f.jump(join, &result);
    } else {
        f.jump(join, &[fuel, cur]);
    }
    f.switch_to_block(slow);
    f.set_cold_block(slow);
    let zero = f.iconst(I32, 0);
    out.count_intrinsic(f, target, Some(zero));
    Some(())
}

// 在循环里先找空位，再等调用者的检查全部通过后插入。两步之间不允许写堆。
#[derive(Clone, Copy)]
pub(in crate::jit::compiler) struct Insert {
    pub hit: Block,
    pub table: Value,
    pub input: [Value; 7],
    pub null: Value,
    pub output: [Value; 2], // 写入地址、剩余回跳预算
    node: usize,
    hash: i32,
    key: i32,
    value: i32,
    next: i32,
    size: i32,
    changes: i32,
    threshold: i32,
}

impl Insert {
    pub(in crate::jit::compiler) fn search(
        &self,
        f: &mut Function,
        out: &Output,
        pass: Block,
        slow: Block,
    ) {
        let [slot, first, fuel, _, wanted, ..] = self.input;
        let scan = f.create_block();
        let cur = f.append_block_param(scan, I32);
        let left = f.append_block_param(scan, I32);
        let depth = f.append_block_param(scan, I32);
        let max = f.iconst(I32, MAX_CHAIN_BEFORE_APPEND);
        f.brif(first, scan, &[first, fuel, max], pass, &[slot, fuel]);
        f.switch_to_block(scan);
        heap::check(f, depth, slow);
        let ptr = node_address(f, out, cur, slow);
        // 哈希相同必须走原来的 equals / 覆盖逻辑，不能假设是新键。
        let stored = f.load(I32, Memory::Java, ptr, self.hash);
        let different = f.icmp(IntCC::NotEqual, stored, wanted);
        heap::check(f, different, slow);
        let link = f.iadd_imm(ptr, self.next as i64);
        let next = f.load(I32, Memory::Java, link, 0);
        let left = f.iadd_imm(left, -1);
        heap::check(f, left, slow);
        let depth = f.iadd_imm(depth, -1);
        let tail = f.create_block();
        f.brif(next, scan, &[next, left, depth], tail, &[]);
        f.switch_to_block(tail);
        check_tail(f, ptr, self.node, slow);
        f.jump(pass, &[link, left]);
    }
    pub(in crate::jit::compiler) fn commit(&self, f: &mut Function, out: &Output, slow: Block) {
        let [_, _, _, owner, wanted, query, item] = self.input;
        let dest = self.output[0];
        let node = &out.classes[self.node];
        let size = f.load(I32, Memory::Java, owner, self.size);
        let limit = f.load(I32, Memory::Java, owner, self.threshold);
        let fits = f.icmp(IntCC::SignedLessThan, size, limit);
        heap::check(f, fits, slow);
        let changes = f.load(I32, Memory::Java, owner, self.changes);
        // 预留成功之后不再回退。TLAB 已清零，next 初值为 null。
        let cursor = tlab::reserve_instance(f, out, node, slow);
        let new = tlab::encode(f, cursor);
        let base = out.tlab_address(f, cursor);
        let tag = f.iconst(I32, (node.id as i64) << CLASS_SHIFT);
        f.store(tag, base, 0);
        f.store(wanted, base, self.hash);
        f.store(query, base, self.key);
        f.store(item, base, self.value);
        tlab::publish(f, out, new);
        store_link(f, out, dest, new, Some([query, item]));
        let changes = f.iadd_imm(changes, 1);
        heap::store(f, owner, self.changes, I32, Reg(Int, changes));
        let size = f.iadd_imm(size, 1);
        heap::store(f, owner, self.size, I32, Reg(Int, size));
    }
}

// 目标已验证为连续的引用槽。发布新节点时还要保护它指向的两个对象。
fn store_link(
    f: &mut Function,
    out: &Output,
    dest: Value,
    value: Value,
    children: Option<[Value; 2]>,
) -> Inst {
    let barrier = out.marking_branch(f);
    let store = f.atomic_store(value, dest);
    if let Some(barrier) = barrier {
        let done = f.create_block();
        f.jump(done, &[]);
        f.switch_to_block(barrier);
        let [key, item] = children.unwrap_or_else(|| [f.iconst(I32, 0); 2]);
        let addr = f.iconst(I64, crate::jit::runtime::store_link as *const () as i64);
        f.indirect(addr, &[out.heap, dest, value, key, item], &[]);
        f.jump(done, &[]);
        f.switch_to_block(done);
    }
    store
}

pub(in crate::jit::compiler) fn resize(
    f: &mut Function,
    out: &mut Output,
    args: &Registers,
    target: MethodIndex,
    join: Block,
) -> Option<()> {
    let map = &out.classes[target.class_id as usize];
    let node = node_class(out.classes)?;
    let table = heap::plain_offset(map, "table", "[Ljava/util/HashMap$Node;")?;
    let threshold = heap::plain_offset(map, "threshold", "I")?;
    let hash = heap::plain_offset(node, "hash", "I")?;
    let next = heap::plain_offset(node, "next", "Ljava/util/HashMap$Node;")?;
    let id = args.get(0, Ref)?;
    let slow = f.create_block();
    let start = tlab::decode(f, id);
    let owner = out.address(f, start);
    let tag = f.load(I32, Memory::ReadOnly, owner, 0);
    let exact = f.icmp_imm(IntCC::Equal, tag, (map.id as i64) << CLASS_SHIFT);
    heap::check(f, exact, slow);
    let mut params = vec![(I64, out.heap), (I64, out.table), (I32, id)];
    for n in [node.id as u32, table, threshold, hash, next] {
        params.push((I32, f.iconst(I32, n.into())));
    }
    let result = abi::helper(f, grow as *const () as usize, &params, I32);
    let ok = f.icmp_imm(IntCC::NotEqual, result, 0);
    out.count_intrinsic(f, target, Some(ok));
    f.brif(ok, join, &[args.fuel, result], slow, &[]);
    f.switch_to_block(slow);
    Some(())
}

// 只处理 Java 8 已分配普通表的翻倍。先计算新桶头和需要改变的 next，
// 任何检查失败都能从 resize 入口重试。限制扫描量，避免长时间不响应安全点。
extern "C" fn grow(
    heap: &mut Heap,
    rt: &crate::jit::runtime::Runtime<'_>,
    map: u32,
    node: u32,
    table: u32,
    threshold: u32,
    hash: u32,
    next: u32,
) -> u32 {
    use std::sync::atomic::Ordering::Relaxed;
    let old = heap.load_field32(map, table, Relaxed);
    let Some(n) = heap.jit_reference_length(old, node) else {
        return 0;
    };
    let limit = heap.load_field32(map, threshold, Relaxed);
    if !(16..=crate::jit::LOOP_BUDGET as u32).contains(&n)
        || !n.is_power_of_two()
        || !(1..=n).contains(&limit)
    {
        return 0;
    }
    use std::sync::atomic::{AtomicU32, Ordering::Acquire};
    // 实验仅测线程私有的 map。遇到分段和已初始化的树节点类，交回原方法。
    if heap.split_count.load(Acquire) != 0 {
        return 0;
    }
    if n >= 64 {
        // Node 来自启动加载器。查同一名称空间，避免每次扩容遍历所有已加载的类。
        let Ok(classes) = rt.space.class_map.try_read() else {
            return 0;
        };
        if classes
            .get("java/util/HashMap$TreeNode")
            .is_some_and(|&id| rt.space.classes[id].init.initialized())
        {
            return 0;
        }
    }
    let Some(new) = heap.jit_grow_references(rt.space, old, node, n, |heap, slots, heads| {
        let Some(fields) = heap.jit_field_reader(rt.space, node, hash, next) else {
            return false;
        };
        // 容量翻倍后，每个旧桶只对应新表上、下半区的两个固定槽。
        let (low, high) = heads.split_at(n as usize);
        for ((slot, lo), hi) in slots.iter().zip(low).zip(high) {
            let mut cur = slot.load(Relaxed);
            if cur == 0 {
                continue;
            }
            let (h, mut link) = fields.node(cur);
            let buckets = [lo, hi];
            let mut side = usize::from(h & n != 0);
            buckets[side].store(cur, Relaxed);
            cur = link.load(Relaxed);
            if cur == 0 {
                continue;
            }
            let mut other: Option<&AtomicU32> = None;
            while cur != 0 {
                let (hash, next_link) = fields.node(cur);
                let next_id = next_link.load(Relaxed);
                let dest = usize::from(hash & n != 0);
                if side != dest {
                    if let Some(prev) = other {
                        heap.store_reference(prev, cur);
                    } else {
                        buckets[dest].store(cur, Relaxed);
                    }
                    other = Some(link);
                    side = dest;
                }
                link = next_link;
                cur = next_id;
            }
            if let Some(prev) = other {
                heap.store_reference(prev, 0);
            }
        }
        true
    }) else {
        return 0;
    };
    heap.put_field_i32(map, threshold, (limit * 2) as i32);
    heap.put_field_reference(map, table, new);
    new
}
