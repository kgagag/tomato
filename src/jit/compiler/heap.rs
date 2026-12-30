//! 生成堆访问指令。引用是以 8 字节为单位的偏移加一。
use super::*;
use crate::common::param::DataType;
use crate::jit::runtime::Runtime;
use crate::runtime::heap::{ARRAY_HEADER_SIZE, CLASS_SHIFT, OBJECT_HEADER_SIZE, SHAPE_MASK};
use std::mem::offset_of;

// 与 Heap::read/write 一样按字段宽度访问，窄字段更新保留同一字中的其它字段。
fn word(f: &mut Function, ptr: Value, offset: i32) -> (Value, Value) {
    let addr = f.iadd_imm(ptr, i64::from(offset));
    let base = f.band_imm(addr, -4);
    // 32 位移位只取距离的低 5 位，地址左移 3 位后只剩字内偏移参与移位。
    let addr = f.ireduce(I32, addr);
    (base, f.ishl_imm(addr, 3))
}

// 对象头只占 4 字节，旁边可能是被其它线程修改的字段，不能合成 64 位读。
fn split_header(f: &mut Function, tag: Value) -> (Value, Value) {
    let shape = f.band_imm(tag, i64::from(SHAPE_MASK));
    let object = f.icmp_imm(IntCC::Equal, shape, 0);
    let class = f.ushr_imm(tag, CLASS_SHIFT as i64);
    (object, class)
}

fn array_header(f: &mut Function, ptr: Value) -> (Value, Value) {
    // 已经以 Acquire 验过起始位。数组头的两个字在发布后不再变化。
    (
        f.load(I32, Memory::ReadOnly, ptr, 0),
        f.load(I32, Memory::ReadOnly, ptr, 4),
    )
}

// 标准库内建也必须核对字段声明，不能把定制运行库的 volatile 当作普通字段。
pub(super) fn plain_offset(class: &Class, name: &str, desc: &str) -> Option<u32> {
    use crate::classfile::class::FieldAccessFlag as Flag;
    let flags = class.field_info.get(name)?.access_flag;
    if Flag::Volatile.is_set(flags) || Flag::Static.is_set(flags) {
        return None;
    }
    concat::offset(class, name, desc)
}

pub(super) fn load(f: &mut Function, ptr: Value, offset: i32, ty: Type) -> Value {
    if ty == I32 || ty == I64 {
        let addr = f.iadd_imm(ptr, i64::from(offset));
        return f.atomic_load(ty, addr);
    }
    let (base, shift) = word(f, ptr, offset);
    let bits = f.atomic_load(I32, base);
    let value = f.ushr(bits, shift);
    f.ireduce(ty, value)
}

pub(super) fn store(f: &mut Function, ptr: Value, offset: i32, ty: Type, Reg(k, v): Reg) {
    if ty == I32 || ty == I64 {
        let raw = if matches!(k, Float | Double) {
            f.bitcast(ty, v)
        } else {
            v
        };
        let base = f.iadd_imm(ptr, i64::from(offset));
        f.atomic_store(raw, base);
        return;
    }
    let (base, shift) = word(f, ptr, offset);
    let bits = (1i64 << ty.bits()) - 1;
    let mask = f.iconst(I32, bits);
    let truncated = match f.constant(v) {
        Some(n) => f.iconst(I32, n & bits),
        None => f.band(v, mask),
    };
    let value = if f.constant(truncated) == Some(0) {
        truncated
    } else {
        f.ishl(truncated, shift)
    };
    let mask = f.ishl(mask, shift);
    f.atomic_masked_store(base, mask, value);
}

fn widen(f: &mut Function, raw: Value, k: Kind, ty: Type, signed: bool) -> Reg {
    Reg(
        k,
        match k {
            Float | Double => f.bitcast(k.ty(), raw),
            Int if ty != I32 && signed => f.sextend(I32, raw),
            Int if ty != I32 => f.uextend(I32, raw),
            _ => raw,
        },
    )
}

// 同一条字节码的所有检查共用一个回退点，失败时还原到本条指令之前。
pub(super) fn check(f: &mut Function, ok: Value, fail: Block) {
    let next = f.create_block();
    f.brif(ok, next, &[], fail, &[]);
    f.switch_to_block(next);
}

// 只沿唯一来路复用完全相同的数组、下标和元素类型。数组内容仍逐次读取。
#[derive(Clone, Copy)]
pub(super) struct ArrayCheck {
    block: Block,
    id: Value,
    index: Value,
    op: u8,
    start: Value,
    tag: Value,
    boolean: Option<Value>,
}

// Object[] 也能接收 String[] 和 int[][]，它们的元素都是引用。
pub(super) fn reference_array(f: &mut Function, tag: Value) -> Value {
    let shape = f.band_imm(tag, i64::from(SHAPE_MASK));
    f.icmp_imm(IntCC::UnsignedGreaterThanOrEqual, shape, 12)
}

fn primitive_array(f: &mut Function, tag: Value, atype: u8) -> Value {
    f.icmp_imm(IntCC::Equal, tag, i64::from(atype))
}

pub(super) struct ArraySlot {
    pub ptr: Value,
    pub array: Value,
    pub index: Value,
}

pub(super) enum ArrayAccess {
    Any,
    Primitive(u8),
    Reference,
    StringStore(usize),
}

// 已验证的对象地址，仅沿没有其他入口的后续路径传递。
#[derive(Clone, Copy)]
pub(super) struct FieldCheck {
    block: Block,
    id: Value,
    owner: usize,
    ptr: Value,
}

#[derive(Clone, Copy)]
pub(super) struct ArrayHeader {
    start: Value,
    tag: Value,
    length: Value,
    min_length: i32,
}

impl ArrayHeader {
    // 只认实际下标寄存器的常量定义，跳转合并的变量仍按动态下标处理。
    fn covers(&self, f: &Function, index: Value) -> bool {
        f.constant(index)
            .is_some_and(|n| (0..i64::from(self.min_length)).contains(&n))
    }
}

impl Registers {
    // 只考虑循环中不再改写的局部变量。多个常量下标共用一次长度检查。
    pub(super) fn loop_array_lengths(
        &self,
        code: &[Instruction],
        written: &[Option<usize>],
    ) -> Vec<Option<i32>> {
        // 仅提升循环头第一个基本块中的访问。第一条分支可以跳过整个循环体，
        // 也可以绕过同一数组上更大的下标。后续检查由快速路径在首轮执行。
        let end = code
            .iter()
            .position(|i| {
                i.dest.is_some() || !i.cases.is_empty() || matches!(i.op, 0xac..=0xb1 | 0xbf)
            })
            .unwrap_or(code.len());
        let code = &code[..end];
        let mut lengths = vec![None; self.locals.len()];
        for (pos, ins) in code.iter().enumerate() {
            if !matches!(ins.op, 0x19 | 0x2a..=0x2d) {
                continue;
            }
            let (_, slot) = local_slot(ins);
            if self.get(slot, Ref).is_none()
                || written
                    .get(slot)
                    .is_none_or(|last| last.is_some_and(|pc| pc >= code[0].pc))
            {
                continue;
            }
            let required = match &code[pos + 1..] {
                [first, ..] if first.op == 0xbe => 0,
                [index, load, ..] if matches!(load.op, 0x2e..=0x35) => match index.op {
                    0x03..=0x08 => i32::from(index.op) - 2,
                    0x10 | 0x11 if index.arg >= 0 => index.arg + 1,
                    0x15 | 0x1a..=0x1d => 0,
                    _ => continue,
                },
                _ => continue,
            };
            lengths[slot] = lengths[slot].max(Some(required));
        }
        lengths
    }
}

impl Output<'_> {
    // 只提前读不可变的数组头。空引用等情况从循环头解释，零次循环也不会提前抛错。
    pub(super) fn hoist_arrays(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        lengths: Vec<Option<i32>>,
        fixed: &mut Vec<(usize, Reg)>,
    ) {
        for (slot, length) in lengths.into_iter().enumerate() {
            let (Some(min_length), reg @ Reg(Ref, id)) = (length, r.locals[slot]) else {
                continue;
            };
            let fail = f.create_block();
            let start = self.offset(f, id, fail);
            let ptr = self.address(f, start);
            let (tag, length) = array_header(f, ptr);
            let shape = f.band_imm(tag, i64::from(SHAPE_MASK));
            let mut ok = f.icmp_imm(IntCC::NotEqual, shape, 0);
            if min_length > 0 {
                let fits = f.icmp_imm(
                    IntCC::UnsignedGreaterThanOrEqual,
                    length,
                    i64::from(min_length),
                );
                ok = f.band(ok, fits);
            }
            self.checked_at(f, ok, fail, r, pc, ResumeKind::LoopArray);
            self.loop_arrays.insert(
                id,
                ArrayHeader {
                    start,
                    tag,
                    length,
                    min_length,
                },
            );
            fixed.push((slot, reg));
        }
    }

    // 已解析的一维引用数组按类编号精确匹配。多维数组、不同类加载器、协变、
    // 未解析元素和分段数组仍走完整的运行时检查。
    pub(super) fn exact_array(
        &self,
        f: &mut Function,
        id: Value,
        rank: u8,
        base: &str,
    ) -> Option<Block> {
        let class = self
            .classes
            .iter()
            .find(|c| c.loader.namespace() == 0 && c.class_name == base)?;
        if rank != 1 {
            return None;
        }
        let expected = crate::runtime::heap::reference_array_tag(class.id as u32);
        let done = f.create_block();
        let test = f.create_block();
        let slow = f.create_block();
        f.brif(id, test, &[], done, &[]);
        f.switch_to_block(test);
        let ptr = self.pointer(f, id, slow);
        let tag = f.load(I32, Memory::ReadOnly, ptr, 0);
        let exact = f.icmp_imm(IntCC::Equal, tag, i64::from(expected));
        f.brif(exact, done, &[], slow, &[]);
        f.switch_to_block(slow);
        Some(done)
    }

    pub(super) fn check_array_type(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        id: Value,
        atype: u8,
    ) {
        // null 可以作为参数、返回值或字段值。非空时只需核对数组头。
        let done = f.create_block();
        let non_null = f.create_block();
        let fail = f.create_block();
        f.brif(id, non_null, &[], done, &[]);
        f.switch_to_block(non_null);
        let ptr = self.pointer(f, id, fail);
        let tag = f.load(I32, Memory::ReadOnly, ptr, 0);
        let ok = if atype == 12 {
            reference_array(f, tag)
        } else {
            primitive_array(f, tag, atype)
        };
        self.checked(f, ok, fail, r, pc);
        f.jump(done, &[]);
        f.switch_to_block(done);
    }

    // Operation 保持 Arc 存活。机器码嵌入槽的地址，每次读取实际的值。
    pub(super) fn static_field(
        &mut self,
        f: &mut Function,
        field: crate::jit::runtime::StaticField,
        direct: bool,
    ) -> Value {
        if direct {
            let ptr = f.iconst(I64, field.slot() as i64);
            self.operations.push(Arc::new(Operation::Static(field)));
            return f.atomic_load(I64, ptr);
        }
        let ptr = self.operation(f, Operation::Static(field));
        abi::helper(
            f,
            crate::jit::runtime::read_static as *const () as usize,
            &[(I64, ptr)],
            I64,
        )
    }

    pub(super) fn checked(
        &mut self,
        f: &mut Function,
        ok: Value,
        fail: Block,
        r: &Registers,
        pc: usize,
    ) {
        self.checked_at(f, ok, fail, r, pc, ResumeKind::Guard);
    }

    fn checked_at(
        &mut self,
        f: &mut Function,
        ok: Value,
        fail: Block,
        r: &Registers,
        pc: usize,
        kind: ResumeKind,
    ) {
        let pass = f.create_block();
        f.brif(ok, pass, &[], fail, &[]);
        f.switch_to_block(fail);
        f.set_cold_block(fail);
        self.spill(f, r, pc, kind);
        f.switch_to_block(pass);
    }

    fn gc_flag(&self, f: &mut Function, offset: usize) -> Value {
        let flag = f.load(I64, Memory::ReadOnly, self.table, offset as i32);
        f.result(Op::GcFlag, &[flag], I32)
    }

    // 启用屏障后，收集器先握手再采样根。检查与提交之间不能有安全点。
    pub(super) fn require_no_marking(&self, f: &mut Function, slow: Block) {
        if self.concurrent_gc {
            let active = self.gc_flag(f, offset_of!(Runtime, marking));
            let idle = f.icmp_imm(IntCC::Equal, active, 0);
            check(f, idle, slow);
        }
    }

    // 调用方先生成普通路径，再补上标记期间需要的屏障。
    pub(super) fn marking_branch(&self, f: &mut Function) -> Option<Block> {
        self.concurrent_gc.then(|| {
            let barrier = f.create_block();
            self.require_no_marking(f, barrier);
            barrier
        })
    }

    pub(super) fn pointer(&self, f: &mut Function, id: Value, fail: Block) -> Value {
        let offset = self.offset(f, id, fail);
        self.address(f, offset)
    }

    pub(super) fn offset(&self, f: &mut Function, id: Value, fail: Block) -> Value {
        if let Some(obj) = self.fresh.get(&id) {
            return obj.receiver.offset;
        }
        if self.fresh_arrays.contains_key(&id) {
            return tlab::decode(f, id);
        }
        // 仅分配成功的 SSA 值已证明是对象起点。参数、堆读取和 GC 后重入仍校验。
        let max = f.load(
            I32,
            Memory::ReadOnly,
            self.table,
            offset_of!(Runtime, max_id) as i32,
        );
        let valid = f.icmp(IntCC::UnsignedLessThanOrEqual, id, max);
        if self.optimize_loop {
            f.reference_bounds.insert(valid);
        }
        check(f, valid, fail);
        // 起始位同时检查 null、未分配空间和指向对象内部的伪引用。
        let ptr = tlab::start_word(f, self, id);
        let live = f.start_bit(ptr, id);
        check(f, live, fail);
        self.check_contiguous(f, id, fail);
        if self.optimized {
            f.record_reference_check(id, max);
        }
        tlab::decode(f, id)
    }

    pub(super) fn check_contiguous(&self, f: &mut Function, id: Value, fail: Block) {
        if self.concurrent_gc {
            let splits = self.gc_flag(f, offset_of!(Runtime, split_count));
            let lookup = f.create_block();
            let done = f.create_block();
            f.brif(splits, lookup, &[], done, &[]);
            f.switch_to_block(lookup);
            let ok = abi::helper(
                f,
                crate::jit::runtime::contiguous as *const () as usize,
                &[(I64, self.heap), (I32, id)],
                I32,
            );
            f.brif(ok, done, &[], fail, &[]);
            f.switch_to_block(done);
        }
    }

    // TLAB 游标从 0 开始，压缩引用从 1 开始。
    pub(super) fn tlab_address(&self, f: &mut Function, cursor: Value) -> Value {
        let offset = f.iadd_imm(cursor, 8);
        self.address(f, offset)
    }

    pub(super) fn address(&self, f: &mut Function, offset: Value) -> Value {
        let base = f.load(
            I64,
            Memory::ReadOnly,
            self.table,
            offset_of!(Runtime, reference_base) as i32,
        );
        f.iadd(base, offset)
    }

    // new 的类号和偏移已经确定。重入时 SSA 值会重新定义，不传播 GC 前的偏移。
    pub(super) fn new_instance(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        class: usize,
    ) -> Reg {
        let fast = tlab::instance(f, self, &self.classes[class]);
        let cid = f.iconst(I64, class as i64);
        let reference = abi::helper(
            f,
            crate::jit::runtime::allocate as *const () as usize,
            &[(I64, self.heap), (I64, self.table), (I64, cid)],
            I64,
        );
        let call = f.value_def(reference).inst().unwrap();
        let reference = if let Some((_, _, done)) = fast {
            f.jump(done, &[reference]);
            f.switch_to_block(done);
            f.block_params(done)[0]
        } else {
            reference
        };
        let id = f.ireduce(I32, reference);
        self.guard(f, id, r, pc);
        let offset = tlab::decode(f, reference);
        self.fresh.insert(
            id,
            objects::Allocation {
                receiver: Receiver {
                    id,
                    offset,
                    class: class as u32,
                    ptr: None,
                },
                call,
                fast: fast.map(|(enter, slow, _)| (enter, slow)),
                fields: vec![],
            },
        );
        if self.optimize_loop {
            self.scalars.start(f, &self.classes[class], id);
        }
        Reg(Ref, id)
    }

    // 最近访问的字段只用来猜测类型，分支汇合后仍须检查实际对象头。
    pub(super) fn field_type_hint(&self, desc: &str) -> Option<usize> {
        let owner = self.last_field?.owner;
        let class = &self.classes[owner];
        let name = desc.strip_prefix('L')?.strip_suffix(';')?;
        (self.optimize_loop && class.loader.namespace() == 0 && class.class_name == name)
            .then_some(owner)
    }

    // 只内联最近一次普通实例检查通过的情况。类号、版本或形状变化仍查运行时。
    pub(super) fn type_guard(
        &mut self,
        f: &mut Function,
        id: Value,
        last: usize,
        exact: Option<usize>,
    ) -> Block {
        let done = f.create_block();
        let slow = f.create_block();
        let nonnull = f.create_block();
        if self.optimize_loop {
            self.loops.null_edges.insert(f.current_block().unwrap(), 1);
        }
        f.brif(id, nonnull, &[], done, &[]);
        f.switch_to_block(nonnull);
        let ptr = self.pointer(f, id, slow);
        let tag = f.load(I32, Memory::ReadOnly, ptr, 0);
        if let Some(owner) = exact {
            let same = f.icmp_imm(IntCC::Equal, tag, (owner as i64) << CLASS_SHIFT);
            let other = f.create_block();
            f.brif(same, done, &[], other, &[]);
            f.switch_to_block(other);
        }
        let (object, class) = split_header(f, tag);
        let versions = f.load(
            I64,
            Memory::Plain,
            self.table,
            offset_of!(Runtime, definitions) as i32,
        );
        let version = f.atomic_load(I64, versions);
        self.guards.versions.push(version);
        let high = f.ishl_imm(version, 32);
        let low = f.ishl_imm(class, 1);
        let low = f.iadd_imm(low, 3);
        let low = f.uextend(I64, low);
        let key = f.bor(high, low);
        let cell = f.iconst(I64, last as i64);
        let value = f.atomic_load(I64, cell);
        let same = f.icmp(IntCC::Equal, key, value);
        let pass = f.band(object, same);
        f.brif(pass, done, &[], slow, &[]);
        f.switch_to_block(slow);
        f.set_cold_block(slow);
        done
    }

    pub(super) fn receiver(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        id: Value,
        class: u32,
        alternate: Option<Block>,
    ) -> Receiver {
        if alternate.is_none() {
            if let Some(this) = self.known_receiver(id).filter(|this| this.class == class) {
                return this;
            }
        }
        if let Some((block, this)) = self.last_cast {
            if Some(block) == f.current_block() && this.id == id && this.class == class {
                let exact = f.icmp_imm(IntCC::NotEqual, this.offset, UNKNOWN_OFFSET);
                if let Some(fail) = alternate {
                    check(f, exact, fail);
                } else {
                    self.guard(f, exact, r, pc);
                }
                return this;
            }
        }
        let cached = self.guards.shared(f, id, guards::Check::Receiver(class));
        let fail = alternate.unwrap_or_else(|| f.create_block());
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let raw = f.load(I32, Memory::ReadOnly, ptr, 0);
        let expected = i64::from(class) << CLASS_SHIFT;
        let ok = f.icmp_imm(IntCC::Equal, raw, expected);
        if alternate.is_some() {
            check(f, ok, fail);
        } else {
            self.checked(f, ok, fail, r, pc);
        }
        Receiver {
            id,
            class,
            ptr: (self.recursive.is_some() && cached.is_none()).then_some(ptr),
            offset: cached.map_or(start, |site| site.remember(f, id, start)),
        }
    }

    // 条件跳转后新建的顺序块只有这一条入边，跳转目标可能还有其它来路。
    pub(super) fn fallthrough(&mut self, from: Block, next: Block) {
        if let Some(array) = &mut self.last_array {
            if array.block == from {
                array.block = next;
            }
        }
        if let Some(last) = &mut self.last_field {
            if last.block == from {
                last.block = next;
            }
        }
    }

    // 刚从同一对象读过字段，地址和非空检查仍有效。实际类恰好是字段所属类时，
    // 可在编译期确定 instanceof 的结果。子类仍走完整的类型判断。
    pub(super) fn field_instanceof(
        &self,
        f: &mut Function,
        id: Value,
        target: usize,
    ) -> Option<Block> {
        let field = self.last_field?;
        if field.block != f.current_block()?
            || field.id != id
            || self.classes[field.owner].loader.namespace() != 0
            || self.classes[target].is_interface()
        {
            return None;
        }
        let tag = f.load(I32, Memory::ReadOnly, field.ptr, 0);
        let exact = f.icmp_imm(IntCC::Equal, tag, (field.owner as i64) << CLASS_SHIFT);
        let result = f.iconst(I32, i64::from(self.inherits(field.owner as u32, target)));
        let done = f.create_block();
        f.append_block_param(done, I32);
        let slow = f.create_block();
        f.brif(exact, done, &[result], slow, &[]);
        f.switch_to_block(slow);
        f.set_cold_block(slow);
        Some(done)
    }

    // 比较失败后仅执行 p = p.link 并回跳。要求此前用同一游标读过同类字段，
    // 这样复制路径已包含空值、起始位和对象类型检查，取 link 时可复用地址。
    pub(super) fn record_scan(
        &mut self,
        f: &Function,
        program: &Program,
        body: &Body,
        code: &[Instruction],
        branch: Inst,
        pos: usize,
    ) -> Option<()> {
        let check = self.last_field?;
        if check.block != f.current_block()? {
            return None;
        }
        let dest = code[pos].dest?;
        let start = code.binary_search_by_key(&dest, |i| i.pc).ok()?;
        let [load, link, store, jump] = code.get(start..start + 4)? else {
            return None;
        };
        if !matches!(load.op, 0x19 | 0x2a..=0x2d)
            || link.op != 0xb4
            || !matches!(store.op, 0x3a | 0x4b..=0x4e)
            || local_slot(load) != local_slot(store)
            || !matches!(jump.op, 0xa7 | 0xc8)
        {
            return None;
        }
        let head_pc = jump.dest?;
        let (head, regs) = self.labels.get(&head_pc)?;
        let cursor = regs.get(local_slot(load).1, Ref)?;
        if cursor != check.id || !regs.stack.is_empty() {
            return None;
        }
        // 表头到比较之间不能改变局部变量，也不能绕过其他循环的安全点。
        let begin = code.binary_search_by_key(&head_pc, |i| i.pc).ok()?;
        if !code.get(begin..pos)?.iter().all(|i| match i.op {
            0x01..=0x11 | 0x15..=0x2d | 0xb4 => true,
            0xc6 | 0xc7 => i.dest.is_some_and(|exit| exit > code[pos].pc),
            _ => false,
        }) {
            return None;
        }
        let (
            Field::Instance {
                owner,
                offset,
                instance_size,
                referent: false,
                ..
            },
            Ref,
            false,
        ) = Field::resolve(
            program.classes,
            body.class,
            link.arg as u16,
            link.op,
            body.constructor,
            &mut Vec::new(),
        )?
        else {
            return None;
        };
        let position = OBJECT_HEADER_SIZE.checked_add(offset)?;
        if owner != check.owner
            || offset.checked_add(4)? > instance_size
            || !position.is_multiple_of(4)
        {
            return None;
        }
        self.loops.chains.insert(
            *head,
            loops::Scan {
                cursor,
                fuel: regs.fuel,
                branch,
                advance_if: true,
                ptr: check.ptr,
                offset: i32::try_from(position).ok()?,
            },
        );
        Some(())
    }

    fn field_address(
        &mut self,
        f: &mut Function,
        before: &Registers,
        pc: usize,
        id: Value,
        owner: usize,
    ) -> Value {
        if let Some(last) = self.last_field {
            if Some(last.block) == f.current_block() && last.id == id && last.owner == owner {
                return last.ptr;
            }
        }
        if let Some(this) = self.known_receiver(id) {
            if self.inherits(this.class, owner) {
                return this.ptr.unwrap_or_else(|| self.address(f, this.offset));
            }
        }
        if self
            .recursive
            .as_ref()
            .is_some_and(|call| call.nullable.contains(&(id, owner)))
        {
            self.guard(f, id, before, pc);
            let offset = tlab::decode(f, id);
            return self.address(f, offset);
        }
        // 紧邻 checkcast 的 getfield 可以沿用精确匹配时的偏移。
        // null、子类和分段对象保留原有的字段检查。
        let reuse = self
            .last_cast
            .filter(|(block, this)| {
                Some(*block) == f.current_block()
                    && this.id == id
                    && self.inherits(this.class, owner)
            })
            .map(|(_, this)| {
                let ok = f.icmp_imm(IntCC::NotEqual, this.offset, UNKNOWN_OFFSET);
                let done = f.create_block();
                f.append_block_param(done, I64);
                let other = f.create_block();
                let ptr = self.address(f, this.offset);
                f.brif(ok, done, &[ptr], other, &[]);
                f.switch_to_block(other);
                done
            });
        let cached = self.guards.shared(f, id, guards::Check::Field(owner));
        let fail = f.create_block();
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        // 普通对象的低位为零，完整对象头相等就同时证明了形状和类号。
        let tag = f.load(I32, Memory::ReadOnly, ptr, 0);
        let same = f.icmp_imm(IntCC::Equal, tag, (owner as i64) << CLASS_SHIFT);
        let ready = f.create_block();
        let other = f.create_block();
        f.brif(same, ready, &[], other, &[]);
        f.switch_to_block(other);
        // 非精确匹配仍须排除数组，再由运行时确认继承关系。
        let (object, actual) = split_header(f, tag);
        self.checked(f, object, fail, before, pc);
        self.access(f, before, pc, Operation::Subclass(owner), actual);
        f.jump(ready, &[]);
        f.switch_to_block(ready);
        let ptr = if let Some(site) = cached {
            let offset = site.remember(f, id, start);
            self.address(f, offset)
        } else {
            ptr
        };
        let ptr = if let Some(done) = reuse {
            f.jump(done, &[ptr]);
            f.switch_to_block(done);
            f.block_params(done)[0]
        } else {
            ptr
        };
        if let Some(block) = f.current_block().filter(|_| self.optimized) {
            self.last_field = Some(FieldCheck {
                block,
                id,
                owner,
                ptr,
            });
        }
        ptr
    }

    pub(super) fn field(
        &mut self,
        f: &mut Function,
        r: &mut Registers,
        ins: &Instruction,
        field: Field,
        k: Kind,
        volatile: bool,
    ) -> Option<()> {
        let (owner, offset, ty, instance_size, reference_write, final_ref, referent) = match field {
            Field::WriteStatic(field, desc, loader) => {
                let reg = *r.stack.last()?;
                if reg.0 != k {
                    return None;
                }
                let value = bits(f, reg);
                f.store(value, self.slots, 0);
                let zero = f.iconst(I32, 0);
                self.access(
                    f,
                    r,
                    ins.pc,
                    Operation::WriteStatic(field, k, desc, loader),
                    zero,
                );
                r.stack.pop();
                return Some(());
            }
            Field::Static { field, immutable } => {
                // 普通静态字段读写共用同一个原子槽。只有 final 基本类型可按常量提升。
                if self.optimize_loop && !immutable && !volatile {
                    // 旧的加锁调用会阻止循环外提，改为直接读取后仍须逐轮加载。
                    self.loops.mark_sync(f);
                }
                let raw = self.static_field(f, field, !volatile);
                if self.optimize_loop && immutable && k != Ref {
                    self.loops.final_reads.insert(f.value_def(raw).inst()?);
                }
                let reg = from_bits(f, raw, k);
                if self.optimize_loop && !volatile && k == Ref {
                    self.guards.stable.insert(reg.1);
                }
                r.stack.push(reg);
                return Some(());
            }
            Field::Instance {
                owner,
                offset,
                ty,
                instance_size,
                reference_write,
                referent,
                final_ref,
            } => (
                owner,
                offset,
                ty,
                instance_size,
                reference_write,
                final_ref,
                referent,
            ),
        };
        let before = r.clone();
        let value = if ins.op == 0xb5 {
            Some(r.pop(k)?)
        } else {
            None
        };
        let id = r.pop(Ref)?;
        if let Some(desc) = reference_write {
            self.scalars.publish(f, value?);
            self.access(
                f,
                &before,
                ins.pc,
                Operation::Descriptor(TypeCheck::new(desc, self.classes[owner].loader)),
                value?,
            );
        }
        let ptr = self.field_address(f, &before, ins.pc, id, owner);
        let width = match ty {
            DataType::Boolean | DataType::Byte => I8,
            DataType::Char | DataType::Short => I16,
            DataType::Long | DataType::Double => I64,
            DataType::Int | DataType::Float | DataType::Reference(_) | DataType::Array { .. } => {
                I32
            }
            DataType::Unknown => return None,
        };
        // 字段偏移从头部之后算起，对齐则要看相对对象起点的实际位置。
        let position = OBJECT_HEADER_SIZE.checked_add(offset)?;
        let displacement = i32::try_from(position).ok()?;
        if !position.is_multiple_of(width.bytes())
            || offset.checked_add(width.bytes())? > instance_size
        {
            return None;
        }
        // 弱引用在标记期间的读取必须与关闭标记队列互斥。
        if k == Ref && value.is_none() && referent {
            if let Some(barrier) = self.marking_branch(f) {
                let done = f.create_block();
                let result = f.append_block_param(done, I32);
                let raw = load(f, ptr, displacement, I32);
                f.jump(done, &[raw]);
                f.switch_to_block(barrier);
                self.access(f, &before, ins.pc, Operation::ReadReferent(offset), id);
                let value = read(f, self.slots, 0, Ref);
                f.jump(done, &[value.1]);
                f.switch_to_block(done);
                r.stack.push(Reg(Ref, result));
                return Some(());
            }
        }
        let scalar = self.scalars.field(f, owner, id, offset);
        if let Some(v) = value {
            let v = if ty == DataType::Boolean {
                f.band_imm(v, 1)
            } else {
                v
            };
            let barrier = if k == Ref {
                self.marking_branch(f)
            } else {
                None
            };
            store(f, ptr, displacement, width, Reg(k, v));
            if self.optimize_loop && ty == DataType::Int && scalar.is_none() {
                let inst = f.last_inst(f.current_block()?)?;
                self.loops.int_fields.insert(inst, position);
            }
            if let Some(object) = self
                .fresh
                .get_mut(&id)
                .filter(|_| width.bytes() >= 4 && scalar.is_none())
            {
                let inst = f.last_inst(f.current_block()?)?;
                object.record(f, ptr, position, inst);
            }
            if let Some(barrier) = barrier {
                let done = f.create_block();
                f.jump(done, &[]);
                f.switch_to_block(barrier);
                let bits = f.uextend(I64, v);
                f.store(bits, self.slots, 0);
                self.access(f, &before, ins.pc, Operation::StoreReference(offset), id);
                f.jump(done, &[]);
                f.switch_to_block(done);
            }
            // 直接写入和屏障写入都要更新寄存器中的字段副本。
            if let Some((same, var)) = scalar {
                if k == Int && width == I32 {
                    let store = f.last_inst(f.current_block()?)?;
                    self.loops.private.insert(store, same);
                }
                let old = f.use_var(var);
                let next = f.select(same, v, old);
                f.def_var(var, next);
            }
        } else {
            let raw = if let Some((same, var)) = scalar {
                let cached = f.use_var(var);
                let miss = f.create_block();
                let done = f.create_block();
                let read = f.append_block_param(done, I32);
                f.brif(same, done, &[cached], miss, &[]);
                f.switch_to_block(miss);
                self.loops.misses.push(miss);
                let val = load(f, ptr, displacement, width);
                f.jump(done, &[val]);
                f.switch_to_block(done);
                read
            } else if !volatile && !referent && width == I32 && !self.fresh.contains_key(&id) {
                // 普通字段直接使用对齐的 32 位 LDR。volatile、弱引用和待消除的分配沿用原路径。
                f.load(I32, Memory::Java, ptr, displacement)
            } else {
                load(f, ptr, displacement, width)
            };
            if let Some(object) = self
                .fresh
                .get_mut(&id)
                .filter(|_| width.bytes() >= 4 && scalar.is_none())
            {
                let inst = f.value_def(raw).inst()?;
                object.record(f, ptr, position, inst);
            }
            if self.optimize_loop && ty == DataType::Int && scalar.is_none() {
                let inst = f.value_def(raw).inst()?;
                self.loops.int_fields.insert(inst, position);
            }
            // 例如内部类指向外部对象的 final 字段。每次仍读字段，只复用相同引用的检查。
            if self.optimize_loop && final_ref && self.guards.stable.contains(&id) {
                self.guards.stable.insert(raw);
            }
            let raw = if ty == DataType::Boolean {
                f.icmp_imm(IntCC::Equal, raw, 1)
            } else {
                raw
            };
            r.stack.push(widen(
                f,
                raw,
                k,
                width,
                matches!(ty, DataType::Byte | DataType::Short),
            ));
        }
        Some(())
    }

    pub(super) fn check_reference_store(
        &mut self,
        f: &mut Function,
        before: &Registers,
        pc: usize,
        array: Value,
        array_tag: Value,
        value: Value,
    ) {
        let ready = f.create_block();
        let slow = f.create_block();

        let cache = self.guards.store(f, array, value);
        // 已核对数组类型和下标。null 可写入任何引用数组。
        let non_null = f.create_block();
        f.brif(value, non_null, &[], ready, &[]);
        f.switch_to_block(non_null);

        // newarray/anewarray 的结果类型已知。目标必须恰好多一维，且元素类型完全一致。
        if let Some(&Some(tag)) = self.fresh_arrays.get(&value) {
            let exact = f.icmp_imm(IntCC::Equal, array_tag, i64::from(tag));
            let other = f.create_block();
            f.brif(exact, ready, &[], other, &[]);
            f.switch_to_block(other);
        }

        let shape = f.band_imm(array_tag, i64::from(SHAPE_MASK));
        let one_dim = f.icmp_imm(IntCC::Equal, shape, 12);
        check(f, one_dim, slow);
        let component = f.ushr_imm(array_tag, i64::from(CLASS_SHIFT));
        // 看实际数组的元素类。Object[] 变量也可能指向 String[]。
        if let Some(object) = self
            .classes
            .iter()
            .find(|c| c.class_name == "java/lang/Object")
        {
            let is_object = f.icmp_imm(IntCC::Equal, component, object.id as i64);
            let typed = f.create_block();
            f.brif(is_object, ready, &[], typed, &[]);
            f.switch_to_block(typed);
        }

        // 已知是 String 的结果写入 String[] 时无需重新读取刚分配的对象头。
        if self
            .known_types
            .get(&value)
            .is_some_and(|ty| ty == "Ljava/lang/String;")
        {
            if let Some(string) = self
                .classes
                .iter()
                .find(|c| c.loader == Loader::Bootstrap && c.class_name == "java/lang/String")
            {
                let same = f.icmp_imm(IntCC::Equal, component, string.id as i64);
                let other = f.create_block();
                f.brif(same, ready, &[], other, &[]);
                f.switch_to_block(other);
            }
        }
        // 新对象的类号已知，无需再读对象头。其他值仍检查实际对象头。
        let exact = if let Some(obj) = self.fresh.get(&value) {
            f.icmp_imm(IntCC::Equal, component, i64::from(obj.receiver.class))
        } else {
            let ptr = self.pointer(f, value, slow);
            let tag = f.load(I32, Memory::ReadOnly, ptr, 0);
            let (object, actual) = split_header(f, tag);
            let same = f.icmp(IntCC::Equal, actual, component);
            f.band(object, same)
        };
        f.brif(exact, ready, &[], slow, &[]);

        f.switch_to_block(slow);
        let bits = f.uextend(I64, value);
        f.store(bits, self.slots, 0);
        self.access(f, before, pc, Operation::ArrayStore, array);
        f.jump(ready, &[]);
        f.switch_to_block(ready);
        if let Some((site, key)) = cache {
            // 未解析组件和多维数组继续按运行时的加载器规则检查。
            let shape = f.band_imm(array_tag, i64::from(SHAPE_MASK));
            let resolved = f.icmp_imm(IntCC::Equal, shape, 12);
            let zero = f.iconst(I32, 0);
            let valid = f.select(resolved, array, zero);
            site.remember(f, valid, key);
        }
    }

    // 循环里同一访问点只复用通过类型检查的数组头。每轮重读对象引用，
    // 仍检查当前下标。普通入口、OSR 和 GC 后恢复都会重新初始化 guards。
    pub(super) fn guarded_array(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        id: Value,
        kind: ArrayAccess,
    ) -> Option<(Value, Value)> {
        let site = self.guards.offset(f, id);
        if site.is_none() && !matches!(kind, ArrayAccess::StringStore(_)) {
            return None;
        }
        let fail = f.create_block();
        let start = self.offset(f, id, fail);
        let ptr = self.address(f, start);
        let tag = f.load(I32, Memory::ReadOnly, ptr, 0);
        let valid =
            match kind {
                ArrayAccess::Any => f.band_imm(tag, i64::from(SHAPE_MASK)),
                ArrayAccess::Primitive(8) => {
                    let bytes = primitive_array(f, tag, 8);
                    let bools = primitive_array(f, tag, 4);
                    f.bor(bytes, bools)
                }
                ArrayAccess::Primitive(atype) => primitive_array(f, tag, atype),
                ArrayAccess::Reference => reference_array(f, tag),
                ArrayAccess::StringStore(class) => {
                    let array_tag = |class: usize| ((class as i64) << CLASS_SHIFT) | 12;
                    let typed = f.icmp_imm(IntCC::Equal, tag, array_tag(class));
                    if let Some(object) = self.classes.iter().find(|c| {
                        c.loader == Loader::Bootstrap && c.class_name == "java/lang/Object"
                    }) {
                        let objects = f.icmp_imm(IntCC::Equal, tag, array_tag(object.id));
                        f.bor(typed, objects)
                    } else {
                        typed
                    }
                }
            };
        self.checked(f, valid, fail, r, pc);
        let len = f.load(I32, Memory::Plain, ptr, 4);
        if let Some(site) = site {
            // 仅缓存长度。地址从压缩引用恢复，不截断 4 GiB 以上的偏移。
            let length = f.uextend(I64, len);
            let data = site.remember(f, id, length);
            let len = f.ireduce(I32, data);
            let start = tlab::decode(f, id);
            Some((start, len))
        } else {
            Some((start, len))
        }
    }

    // 已经通过类型和范围检查。提交后没有回退边，不能重放构建器追加或数组写入。
    pub(super) fn store_refs(
        &self,
        f: &mut Function,
        dst: ArraySlot,
        first: Value,
        stride: u32,
        count: u32,
    ) {
        let barrier = self.marking_branch(f);
        for n in 0..count {
            let (ptr, value) = if n == 0 {
                (dst.ptr, first)
            } else {
                (
                    f.iadd_imm(dst.ptr, 4 * i64::from(n)),
                    f.iadd_imm(first, i64::from(n * stride)),
                )
            };
            f.atomic_store(value, ptr);
        }
        if let Some(barrier) = barrier {
            let done = f.create_block();
            f.jump(done, &[]);
            f.switch_to_block(barrier);
            let addr = f.iconst(I64, crate::jit::runtime::store_refs as *const () as i64);
            let step = f.iconst(I32, i64::from(stride));
            let len = f.iconst(I32, i64::from(count));
            f.indirect(
                addr,
                &[self.heap, dst.array, dst.index, first, step, len],
                &[],
            );
            f.jump(done, &[]);
            f.switch_to_block(done);
        }
    }

    pub(super) fn string_element(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        id: Value,
        index: Value,
        string: usize,
    ) -> Option<Value> {
        let (start, len) = self.guarded_array(f, r, pc, id, ArrayAccess::StringStore(string))?;
        let ptr = self.address(f, start);
        let ok = f.icmp(IntCC::UnsignedLessThan, index, len);
        self.guard(f, ok, r, pc);
        let index = f.uextend(I64, index);
        let pos = f.ishl_imm(index, 2);
        let base = f.iadd_imm(ptr, 8);
        Some(f.iadd(base, pos))
    }

    pub(super) fn array(
        &mut self,
        f: &mut Function,
        r: &mut Registers,
        ins: &Instruction,
    ) -> Option<()> {
        // 数组检查只有退出边，成功路径仍由先前的字段检查支配。
        let field = self
            .last_field
            .filter(|last| Some(last.block) == f.current_block());
        self.array_at(f, r, ins.op, ins.pc, &r.clone())?;
        if let Some(last) = field {
            self.last_field = Some(FieldCheck {
                block: f.current_block()?,
                ..last
            });
        }
        Some(())
    }

    // 合并多条字节码时，数组检查失败必须恢复整个片段执行前的状态。
    pub(super) fn array_at(
        &mut self,
        f: &mut Function,
        r: &mut Registers,
        opcode: u8,
        pc: usize,
        before: &Registers,
    ) -> Option<()> {
        let write = (0x4f..=0x56).contains(&opcode);
        let op = if write { opcode - 0x21 } else { opcode };
        let (k, ty, atype) = match op {
            0x2e => (Int, I32, 10),
            0x2f => (Long, I64, 11),
            0x30 => (Float, I32, 6),
            0x31 => (Double, I64, 7),
            0x32 => (Ref, I32, 12),
            0x33 => (Int, I8, 8),
            0x34 => (Int, I16, 5),
            0x35 => (Int, I16, 9),
            0xbe => (Int, I32, 0),
            _ => return None,
        };
        let value = if write { Some(r.pop(k)?) } else { None };
        let index = if op == 0xbe { None } else { Some(r.pop(Int)?) };
        let id = r.pop(Ref)?;
        let cached_header = self.loop_arrays.get(&id).copied();
        let Some(index) = index else {
            if let Some(array) = cached_header {
                r.stack.push(Reg(Int, array.length));
                return Some(());
            }
            if let Some((_, len)) = self.guarded_array(f, before, pc, id, ArrayAccess::Any) {
                r.stack.push(Reg(Int, len));
                return Some(());
            }
            let fail = f.create_block();
            let ptr = self.pointer(f, id, fail);
            let (tag, len) = array_header(f, ptr);
            let shape = f.band_imm(tag, i64::from(SHAPE_MASK));
            let array = f.icmp_imm(IntCC::NotEqual, shape, 0);
            self.checked(f, array, fail, before, pc);
            r.stack.push(Reg(Int, len));
            return Some(());
        };
        let block = f.current_block()?;
        // bastore 写 0 或 1 时，byte[] 和 boolean[] 的结果相同。
        let normalize = op == 0x33 && value.is_some_and(|v| !matches!(f.constant(v), Some(0 | 1)));
        let cached = self.last_array.filter(|a| {
            a.block == block
                && a.id == id
                && a.index == index
                && a.op == op
                && (!normalize || a.boolean.is_some())
        });
        let access = if k == Ref {
            ArrayAccess::Reference
        } else {
            ArrayAccess::Primitive(atype)
        };
        let array = if let Some(a) = cached {
            a
        } else if let Some((start, len)) = cached_header
            .is_none()
            .then(|| self.guarded_array(f, before, pc, id, access))
            .flatten()
        {
            let valid = f.icmp(IntCC::UnsignedLessThan, index, len);
            self.guard(f, valid, before, pc);
            // 引用写入仍须检查实际元素类型，bastore 需区分 byte 和 boolean。
            let tag = if k == Ref || normalize {
                let ptr = self.address(f, start);
                f.load(I32, Memory::Plain, ptr, 0)
            } else {
                f.iconst(I32, i64::from(atype))
            };
            let boolean = normalize.then(|| primitive_array(f, tag, 4));
            let array = ArrayCheck {
                block: f.current_block()?,
                id,
                index,
                op,
                start,
                tag,
                boolean,
            };
            self.last_array = Some(array);
            array
        } else {
            let fail = f.create_block();
            let (start, tag, len) = if let Some(array) = cached_header {
                (array.start, array.tag, array.length)
            } else {
                let start = self.offset(f, id, fail);
                let ptr = self.address(f, start);
                let (tag, len) = array_header(f, ptr);
                (start, tag, len)
            };
            let mut boolean = None;
            let valid = if k == Ref {
                reference_array(f, tag)
            } else {
                let mut same = primitive_array(f, tag, atype);
                if op == 0x33 {
                    let b = primitive_array(f, tag, 4);
                    same = f.bor(same, b);
                    boolean = Some(b);
                }
                same
            };
            let ok = if cached_header.is_some_and(|a| a.covers(f, index)) {
                valid
            } else {
                // 无符号比较同时拦住负下标。
                let inside = f.icmp(IntCC::UnsignedLessThan, index, len);
                f.band(inside, valid)
            };
            self.checked(f, ok, fail, before, pc);
            let array = ArrayCheck {
                block: f.current_block()?,
                id,
                index,
                op,
                start,
                tag,
                boolean,
            };
            self.last_array = Some(array);
            array
        };
        if let (Ref, Some(value)) = (k, value) {
            self.scalars.publish(f, value);
            self.check_reference_store(f, before, pc, array.id, array.tag, value);
        }
        let ptr = self.address(f, array.start);
        let (ptr, header) = if value.is_none() && ty == I32 {
            (f.iadd_imm(ptr, ARRAY_HEADER_SIZE as i64), 0)
        } else {
            (ptr, ARRAY_HEADER_SIZE)
        };
        let wide = f.uextend(I64, index);
        let delta = f.imul_imm(wide, ty.bytes() as i64);
        let ptr = f.iadd(ptr, delta);
        if let (Ref, Some(value)) = (k, value) {
            let ptr = f.iadd_imm(ptr, i64::from(header));
            self.store_refs(
                f,
                ArraySlot {
                    ptr,
                    array: id,
                    index,
                },
                value,
                0,
                1,
            );
            return Some(());
        }
        if let Some(mut v) = value {
            if let Some(b) = array.boolean.filter(|_| normalize) {
                let bit = f.band_imm(v, 1);
                v = f.select(b, bit, v);
            }
            store(f, ptr, header as i32, ty, Reg(k, v));
        } else {
            let raw = if ty == I32 {
                f.load(I32, Memory::Java, ptr, header as i32)
            } else {
                load(f, ptr, header as i32, ty)
            };
            if self.optimize_loop {
                self.loops.array_reads.insert(raw, id);
                if matches!(k, Ref) {
                    self.loops.links.insert(raw);
                }
            }
            r.stack
                .push(widen(f, raw, k, ty, matches!(op, 0x33 | 0x35)));
        }
        Some(())
    }
}
