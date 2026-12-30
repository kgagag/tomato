use super::*;
impl Output<'_> {
    pub(in crate::jit::compiler) fn record_scan(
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

    pub(super) fn field_address(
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

    pub(in crate::jit::compiler) fn field(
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
}
