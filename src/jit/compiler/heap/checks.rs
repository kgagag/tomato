use super::*;
impl Output<'_> {
    // 只提前读不可变的数组头。空引用等情况从循环头解释，零次循环也不会提前抛错。
    pub(in crate::jit::compiler) fn hoist_arrays(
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
    pub(in crate::jit::compiler) fn exact_array(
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

    pub(in crate::jit::compiler) fn check_array_type(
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
}
