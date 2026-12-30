use super::*;
impl Output<'_> {
    pub(super) fn edge(
        &mut self,
        f: &mut Function,
        pc: usize,
        r: &Registers,
        live: liveness::Live,
    ) -> Option<(Block, Vec<Value>)> {
        let (block, params) = self.labels.entry(pc).or_insert_with(|| {
            let b = f.create_block();
            let mut params = r.clone();
            params.fuel = f.append_block_param(b, I32);
            params.keep_live(live);
            for Reg(k, v) in params.locals.iter_mut().chain(&mut params.stack) {
                if !matches!(k, Empty | Tail) {
                    *v = f.append_block_param(b, k.ty());
                }
            }
            (b, params)
        });
        if params.stack.len() != r.stack.len() {
            return None;
        }
        let mut args = vec![r.fuel];
        for (i, (expect, actual)) in params.all().zip(r.all()).enumerate() {
            if i < params.locals.len() && !live.contains(i) {
                continue;
            }
            if expect.0 != actual.0 {
                return None;
            }
            if !matches!(expect.0, Empty | Tail) {
                args.push(actual.1);
            }
        }
        Some((*block, args))
    }

    pub(super) fn branch_target(
        &mut self,
        f: &mut Function,
        target: usize,
        r: &Registers,
        body: &Body,
        needed: &[liveness::Live],
    ) -> Option<(Block, Vec<Value>)> {
        if (body.start..=body.end).contains(&target) {
            return self.edge(f, target, r, needed[target - body.start]);
        }
        if !body.osr || target >= body.code.len() {
            return None;
        }
        // 分支已消费条件值，恢复点是目标指令，不重做分支前的写入。
        let current = f.current_block()?;
        let exit = f.create_block();
        f.switch_to_block(exit);
        self.spill(f, r, target, ResumeKind::LoopEnd);
        f.switch_to_block(current);
        Some((exit, vec![]))
    }

    pub(super) fn finish(&mut self, f: &mut Function, exit: Exit, value: Option<Value>) {
        let mut index = self.exits.len() as u32;
        if self.typed
            && (self.optimized || self.recursive.is_some())
            && matches!(exit, Exit::Return(..))
        {
            index |= abi::RETURNED;
        }
        let id = f.iconst(I32, i64::from(index));
        self.exits.push(exit);
        if self.typed {
            let bits = value.unwrap_or_else(|| f.load(I64, Memory::Plain, self.slots, 0));
            f.return_(&[id, bits]);
        } else {
            if let Some(value) = value {
                f.store(value, self.slots, 0);
            }
            f.return_(&[id]);
        }
    }

    pub(super) fn spill(&mut self, f: &mut Function, r: &Registers, pc: usize, kind: ResumeKind) {
        let mut frames = Vec::with_capacity(self.parents.len() + 1);
        let mut slot = 0;
        // 从最外层调用者到当前帧。父帧已弹出参数，返回后从 invoke 的下一条继续。
        for (regs, pc, instruction_pc, callee) in self
            .parents
            .iter()
            .map(|p| (&p.regs, p.next, p.pc, Some(p.target)))
            .chain(std::iter::once((r, pc, pc, None)))
        {
            for &reg in regs.all() {
                if !matches!(reg.0, Empty | Tail) {
                    let v = bits(f, reg);
                    f.store(v, self.slots, slot * 8);
                }
                slot += 1;
            }
            frames.push(SavedFrame {
                pc,
                instruction_pc,
                callee,
                kinds: regs.all().map(|v| v.0).collect(),
            });
        }
        let remaining = f.uextend(I64, r.fuel);
        f.store(remaining, self.slots, (SLOTS * 8) as i32);
        self.finish(f, Exit::Resume(frames, kind), None);
    }

    // 失败时恢复指令执行前的栈，由原指令精确抛异常，之前的写操作不会重做。
    pub(super) fn guard(&mut self, f: &mut Function, ok: Value, r: &Registers, pc: usize) {
        let fail = f.create_block();
        self.checked(f, ok, fail, r, pc);
    }

    // 机器码嵌入本版本的只读操作地址。Arc 的分配位置固定，生命周期覆盖编译、
    // 后台发布、运行和挂起恢复，调用时不需要切换解释器的操作表。
    pub(super) fn operation(&mut self, f: &mut Function, op: Operation) -> Value {
        let op = Arc::new(op);
        let address = Arc::as_ptr(&op) as usize;
        self.operations.push(op);
        f.iconst(I64, address as i64)
    }

    pub(super) fn access(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        mut op: Operation,
        id: Value,
    ) {
        // 只有已知不会写入或发布对象的辅助操作可以沿用字段值。
        if !matches!(
            op,
            Operation::Descriptor(..)
                | Operation::ArrayDescriptor(..)
                | Operation::Cast(..)
                | Operation::InstanceOf(..)
                | Operation::Subclass(_)
                | Operation::TypeQuery { .. }
                | Operation::ReadReference
                | Operation::Object(_)
                | Operation::BasicArray(_)
                | Operation::ReferenceArray { .. }
        ) {
            self.scalars.forget(f);
        }
        let mut cached = None;
        // 编译时解析数组描述符，执行时仍按解释器的规则检查实际类型和协变。
        if let Operation::Descriptor(check) | Operation::Cast(check) = &op {
            if check.loader.namespace() == 0 {
                let desc = &check.text;
                let descriptor = matches!(op, Operation::Descriptor(..));
                if descriptor && self.proven_type(id, desc) {
                    return;
                }
                if let Some((rank, atype, base)) =
                    crate::interpreter::instructions::opcode_array::array_type(desc)
                {
                    if rank == 1 && (base.is_none() || base == Some("java/lang/Object")) {
                        self.check_array_type(f, r, pc, id, atype);
                        return;
                    }
                    op = Operation::ArrayDescriptor(rank, atype, base.map(Into::into));
                }
                if descriptor {
                    cached = self.guards.descriptor(f, id, self.table);
                }
            }
        }
        let ptr = self.operation(f, op);
        let done = if self.optimized && cached.is_none() {
            match self.operations.last().unwrap().as_ref() {
                Operation::ArrayDescriptor(rank, 12, Some(name)) => {
                    self.exact_array(f, id, *rank, name)
                }
                Operation::Descriptor(check) if check.loader.namespace() == 0 => {
                    let last = std::ptr::from_ref(&check.last) as usize;
                    let exact = self.field_type_hint(&check.text);
                    Some(self.type_guard(f, id, last, exact))
                }
                _ => None,
            }
        } else {
            None
        };
        let ok = abi::helper(
            f,
            crate::jit::runtime::access as *const () as usize,
            &[
                (I64, self.heap),
                (I64, self.table),
                (I64, ptr),
                (I32, id),
                (I64, self.slots),
            ],
            I32,
        );
        self.guard(f, ok, r, pc);
        if let Some(block) = done {
            f.jump(block, &[]);
            f.switch_to_block(block);
        }
        if let Some((site, version)) = cached {
            site.remember(f, id, version);
        }
    }
}
