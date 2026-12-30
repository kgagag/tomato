use super::*;
impl Output<'_> {
    pub(in crate::jit::compiler) fn field_type_hint(&self, desc: &str) -> Option<usize> {
        let owner = self.last_field?.owner;
        let class = &self.classes[owner];
        let name = desc.strip_prefix('L')?.strip_suffix(';')?;
        (self.optimize_loop && class.loader.namespace() == 0 && class.class_name == name)
            .then_some(owner)
    }

    // 只内联最近一次普通实例检查通过的情况。类号、版本或形状变化仍查运行时。
    pub(in crate::jit::compiler) fn type_guard(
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

    pub(in crate::jit::compiler) fn receiver(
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
    pub(in crate::jit::compiler) fn fallthrough(&mut self, from: Block, next: Block) {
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
    pub(in crate::jit::compiler) fn field_instanceof(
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
}
