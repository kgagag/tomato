use super::*;
impl Output<'_> {
    pub(in crate::jit::compiler) fn check_reference_store(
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
    pub(in crate::jit::compiler) fn guarded_array(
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
    pub(in crate::jit::compiler) fn store_refs(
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

    pub(in crate::jit::compiler) fn string_element(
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

    pub(in crate::jit::compiler) fn array(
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
    pub(in crate::jit::compiler) fn array_at(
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
