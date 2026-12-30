//! 大方法之间按方法编号调用。缓存只在解释器中替换，本次执行期间保持只读。
use super::{
    Exit, Kind, MethodGuard, MethodIndex, MethodLock, Runtime, SavedFrame, Site, State, SLOTS,
};
use crate::{
    common::{
        error::Throwable,
        stack_frame::{push_stack_frame, StackFrame},
    },
    interpreter::instructions::opcode_instanceof,
    runtime::{heap::Heap, metaspace::Metaspace},
};

// 正常返回只传值。退出到解释器时，父方法也要使用临时槽，先保存子方法的有效部分。
pub(super) struct Pending<'a> {
    pub target: MethodIndex,
    pub slot: usize,
    code: &'a std::sync::Arc<super::Compiled>,
    pub exit: &'a Exit,
    pub fuel: u64,
    guard: Option<MethodGuard>,
    values: Vec<u64>,
}

pub(super) fn try_lock(space: &Metaspace, owner: u32, object: u32) -> Option<MethodGuard> {
    if owner == 0 || object == 0 || !space.threads.try_enter(owner, object) {
        return None;
    }
    Some(MethodGuard::held(space.threads.clone(), owner, object))
}

impl Runtime<'_> {
    fn count_link(&mut self, slot: usize, remaining: u64) {
        if self.promote.is_some() {
            return;
        }
        if let Some(tier) = &self.cache[slot].tier {
            let iterations = (super::LOOP_BUDGET as u64).saturating_sub(remaining) as u32;
            if tier.hot(1 + iterations) {
                self.promote = Some(slot);
            }
        }
    }

    pub(super) fn call(
        &mut self,
        heap: &mut Heap,
        slots: &mut [u64; SLOTS + 1],
        target: MethodIndex,
        input: &[Kind],
        result: Option<Kind>,
    ) -> Option<()> {
        // 两种 JIT 都可能调用只有解释器快捷入口、没有独立机器码的方法。
        let method = self.space.method_at(target);
        use crate::classfile::class::MethodAccessFlag as Access;
        let synchronized = Access::Synchronized.is_set(method.access_flag);
        let bootstrap = self.space.classes[target.class_id as usize].loader
            == crate::classloader::loader::Loader::Bootstrap;
        if Access::Native.is_set(method.access_flag) {
            if !bootstrap {
                self.missed = Some("native");
                return None;
            }
            if synchronized {
                self.missed = Some("synchronized");
                return None;
            }
            if matches!(
                crate::native::native::leaf_native(method),
                Some(crate::native::native::LeafNative::IdentityHash)
            ) {
                slots[0] = u64::from(heap.identity_hash(slots[0] as u32) as u32);
                return Some(());
            }
            if method.class_name == "java/lang/Object"
                && method.method_name == "getClass"
                && method.descriptor == "()Ljava/lang/Class;"
            {
                if let Some(mirror) =
                    super::runtime::cached_class(heap, self.space, slots[0] as u32)
                {
                    slots[0] = u64::from(mirror);
                    return Some(());
                }
            }
            self.missed = Some("native");
            return None;
        }
        // 多态调用到这里才知道实际类型，不能把终结登记当成空构造器跳过。
        if method.is_object_init() {
            let class = heap.instance_class(slots[0] as u32)?;
            if self.space.classes[class as usize].has_finalizer {
                self.missed = Some("finalizer");
                return None;
            }
        }
        // 分派和参数检查已经结束。空的 Java 方法无需再占一层本机栈。
        if !synchronized
            && result.is_none()
            && method.descriptor.ends_with(")V")
            && method.attributes.iter().any(
                |a| matches!(a,super::AttributeInfo::Code(c) if c.body.code.as_slice()==[0xb1]),
            )
        {
            return Some(());
        }
        // 复用解释器中已有的无分配操作。这些入口有时根本不会累计到编译阈值。
        if !synchronized
            && method.class_name == "java/lang/String"
            && bootstrap
            && !Access::Static.is_set(method.access_flag)
            && input.len() <= 3
            && !input.contains(&Kind::Tail)
        {
            use crate::common::value::StackFrameValue;
            let mut args = [StackFrameValue::Null; 3];
            for (i, &k) in input.iter().enumerate() {
                args[i] = k.unpack(slots[i]);
            }
            let class = &self.space.classes[target.class_id as usize];
            if let Some(value) = crate::interpreter::instructions::string_intrinsics::evaluate(
                method,
                &args[..input.len()],
                class,
                heap,
            ) {
                slots[0] = super::slots::pack(value);
                return Some(());
            }
        }
        if self.links_left == 0 {
            self.missed = Some("depth");
            return None;
        }
        let state = self
            .methods
            .get(target.class_id as usize)
            .and_then(|c| c.get(target.method_id as usize));
        let slot = match state {
            Some(State::Compiled(slot)) => *slot,
            _ => {
                self.missed = Some(match state {
                    Some(State::Interpreted) => "rejected",
                    Some(State::Queued(_)) => "queued",
                    _ => "cold",
                });
                return None;
            }
        };
        let cached = self.cache.get(slot)?;
        let code = &cached.code;
        // 动态分派时，不同实现的局部变量表长度可能不同。参数之后只能是空槽。
        if cached.site != Site::Method(target)
            || !code.input.starts_with(input)
            || code.input[input.len()..].iter().any(|k| *k != Kind::Empty)
        {
            self.missed = Some("parameters");
            return None;
        }
        let left = if self.calls_left >= 2 {
            self.calls_left - 1
        } else {
            let left = super::runtime::refill_calls(heap, self, self.links_left as u32);
            if left == 0 {
                return None;
            }
            left
        };
        let guard = if code.lock_receiver {
            let Some(guard) = try_lock(self.space, self.thread_object, slots[0] as u32) else {
                self.missed = Some("monitor");
                return None;
            };
            Some(guard)
        } else {
            None
        };
        // 每个剩余的跨方法名额已预留一组 Java 帧，足够一次自递归及其内联帧。
        // 自递归只调用自身，不会同时消耗两份深度额度。总调用预算仍由整条调用链共享。
        let previous_tier = std::mem::replace(&mut self.tier, cached.tier.as_ref());
        self.links_left -= 1;
        let depth = std::mem::replace(&mut self.recursion_left, self.links_left as u32);
        self.calls_left = left;
        // SAFETY: 当前线程的缓存持有所有在用入口的 Arc。已核对参数槽，机器码不会触发 GC 或淘汰代码。
        let id = unsafe { (code.entry)(slots.as_mut_ptr(), heap, self) } as usize;
        self.links_left += 1;
        self.recursion_left = depth;
        self.tier = previous_tier;
        self.count_link(slot, slots[SLOTS]);

        let exit = &code.exits[id];
        let len = match exit {
            Exit::Resume(frames, _) => frames.iter().map(|f| f.kinds.len()).sum(),
            Exit::Return(_, _, kind) => {
                if *kind == result && self.valid_return(code, *kind, slots[0], heap) {
                    return Some(());
                }
                // 交回原来的 return 指令处理不合法的返回值。
                usize::from(kind.is_some())
            }
        };
        self.pending.push(Pending {
            slot,
            target,
            code,
            exit,
            fuel: slots[SLOTS],
            guard,
            values: slots[..len].to_vec(),
        });
        None
    }

    #[inline]
    fn valid_return(
        &self,
        code: &super::Compiled,
        kind: Option<Kind>,
        value: u64,
        heap: &Heap,
    ) -> bool {
        if kind != Some(Kind::Ref) || value == 0 {
            return true;
        }
        code.return_type
            .descriptor(value as u32, heap, self.space)
            .unwrap_or(false)
    }
}

impl Pending<'_> {
    pub(super) fn resume(
        self,
        stack: &mut Vec<StackFrame>,
        space: &Metaspace,
    ) -> Result<(), Throwable> {
        let caller = stack.last_mut().unwrap();
        // 保留 instruction_pc，异常处理器仍然按调用指令定位。
        caller.pc += if caller.code[caller.pc] == 0xb9 { 5 } else { 3 };
        push_stack_frame(stack, space.method_at(self.target))?;
        if let Some(guard) = self.guard {
            stack.last_mut().unwrap().method_lock = MethodLock::Held { _guard: guard };
        }
        match self.exit {
            Exit::Resume(frames, _) => {
                super::continuation::save(
                    stack.last_mut().unwrap(),
                    self.code,
                    Site::Method(self.target),
                    frames,
                );
                restore(stack, space, frames, &self.values)
            }
            Exit::Return(pc, _, kind) => {
                let callee = stack.last_mut().unwrap();
                callee.pc = *pc;
                if let Some(k) = kind {
                    callee.op_stack.push(k.unpack(self.values[0]));
                }
            }
        }
        Ok(())
    }
}

pub(super) fn restore(
    stack: &mut Vec<StackFrame>,
    space: &Metaspace,
    frames: &[SavedFrame],
    slots: &[u64],
) {
    let mut values = slots.iter();
    for saved in frames {
        let current = stack.last_mut().unwrap();
        current.pc = saved.pc;
        current.instruction_pc = saved.instruction_pc;
        for (i, k) in saved.kinds.iter().enumerate() {
            let value = k.unpack(*values.next().unwrap());
            if i < current.local.len() {
                current.local[i] = value;
            } else {
                current.op_stack.push(value);
            }
        }
        if let Some(target) = saved.callee {
            let mut child =
                crate::common::stack_frame::create_stack_frame(space.method_at(target)).unwrap();
            child.thread_object = current.thread_object;
            stack.push(child);
        }
    }
}

// 复用 Java 的窄整数和引用返回规则。检查失败时补建栈帧，由原 return 指令报错。
pub(super) fn return_to_caller(
    caller: &mut StackFrame,
    argc: usize,
    descriptor: &str,
    kind: Option<Kind>,
    bits: u64,
    heap: &Heap,
    space: &Metaspace,
) -> bool {
    let start = caller.op_stack.len() - argc;
    if descriptor == "V" && kind.is_none() {
        caller.op_stack.truncate(start);
        return true;
    }
    let Some(kind) = kind else { return false };
    if Kind::descriptor(descriptor) != Some(kind) {
        return false;
    }
    let mut value = kind.unpack(bits);
    if kind == Kind::Int {
        let Some(narrow) = value.narrow_int(descriptor.as_bytes()[0]) else {
            return false;
        };
        value = narrow;
    }
    if kind == Kind::Ref
        && bits != 0
        && !opcode_instanceof::descriptor_in(
            bits as u32,
            descriptor,
            space.classes[caller.class].loader,
            heap,
            space,
        )
        .unwrap_or(false)
    {
        return false;
    }
    caller.op_stack.truncate(start);
    caller.op_stack.push(value);
    true
}

// 只在当前线程安装优化版时发布入口。编译任务以及其他线程不持有表中地址。
// 哈希冲突只损失一次快路径，机器码必须精确核对目标和所有参数槽。
pub(super) const ENTRIES: usize = 2048;
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Direct {
    pub key: u64,
    pub shape: u64,
    pub entry: usize,
    pub slot: usize,
}

pub(super) static EMPTY: [Direct; ENTRIES] = [Direct {
    key: 0,
    shape: 0,
    entry: 0,
    slot: 0,
}; ENTRIES];

impl Direct {
    pub fn key(m: MethodIndex) -> u64 {
        ((u64::from(m.class_id) << 16) | u64::from(m.method_id)) + 1
    }

    pub fn index(m: MethodIndex) -> usize {
        (m.class_id as usize)
            .wrapping_mul(31)
            .wrapping_add(m.method_id as usize)
            % ENTRIES
    }

    // 3 位无损编码一个槽。过长或不连续的参数表仍用通用调用路径。
    pub fn shape(kinds: impl Iterator<Item = Kind>) -> Option<u64> {
        let mut shape = 0;
        for (i, kind) in kinds.enumerate() {
            if i >= 21 || kind == Kind::Empty || kind as u64 >= 7 {
                return None;
            }
            shape = (shape << 3) | (kind as u64 + 1);
        }
        Some(shape)
    }

    pub fn publish(
        table: &mut Option<Box<[Self; ENTRIES]>>,
        slot: usize,
        target: MethodIndex,
        code: &super::Compiled,
    ) {
        let Some(entry) = code.typed else { return };
        let n = code
            .input
            .iter()
            .rposition(|k| *k != Kind::Empty)
            .map_or(0, |i| i + 1);
        let Some(shape) = Self::shape(code.input[..n].iter().copied()) else {
            return;
        };
        let table = table.get_or_insert_with(|| Box::new(EMPTY));
        table[Self::index(target)] = Self {
            key: Self::key(target),
            shape,
            entry,
            slot,
        };
    }

    pub fn invalidate(table: &mut [Self; ENTRIES], target: MethodIndex) {
        let record = &mut table[Self::index(target)];
        if record.key == Self::key(target) {
            record.key = 0;
        }
    }
}

// 只有非正常返回需要进入运行时，立即复制临时槽，在父调用者恢复前保留子帧。
pub(super) extern "C" fn suspend(
    runtime: &mut Runtime<'_>,
    slot: usize,
    slots: &[u64; SLOTS + 1],
    id: u32,
) -> i32 {
    let cached = &runtime.cache[slot];
    let code = &cached.code;
    let exit = &code.exits[id as usize];
    let Exit::Resume(frames, _) = exit else {
        unreachable!()
    };
    let len: usize = frames.iter().map(|f| f.kinds.len()).sum();
    runtime.pending.push(Pending {
        slot,
        target: cached.site.method(),
        code,
        exit,
        fuel: slots[SLOTS],
        guard: None,
        values: slots[..len].to_vec(),
    });
    0
}

#[cfg(test)]
mod tests {
    use super::{Direct, Kind::*, MethodIndex, EMPTY, ENTRIES};

    #[test]
    fn exact_argument_shape() {
        assert_eq!(Direct::shape([].into_iter()), Some(0));
        assert_ne!(
            Direct::shape([Long, Tail].into_iter()),
            Direct::shape([Double, Tail].into_iter())
        );
        assert_ne!(
            Direct::shape([Int, Ref].into_iter()),
            Direct::shape([Ref].into_iter())
        );
        assert!(Direct::shape([Long, Tail, Empty, Int].into_iter()).is_none());
        assert!(Direct::shape([Int; 21].into_iter()).is_some());
        assert!(Direct::shape([Int; 22].into_iter()).is_none());
    }

    #[test]
    fn collision_does_not_invalidate_another_method() {
        let a = MethodIndex {
            class_id: 0,
            method_id: 0,
        };
        let b = MethodIndex {
            class_id: ENTRIES as u32,
            method_id: 0,
        };
        let index = Direct::index(a);
        assert_eq!(index, Direct::index(b));
        assert_ne!(Direct::key(a), Direct::key(b));
        let mut table = EMPTY;
        table[index].key = Direct::key(a);
        Direct::invalidate(&mut table, b);
        assert_eq!(table[index].key, Direct::key(a));
        Direct::invalidate(&mut table, a);
        assert_eq!(table[index].key, 0);
    }
}
