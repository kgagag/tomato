use super::*;
pub(super) fn scan(stack: &[StackFrame], refs: &mut Vec<u32>) {
    for frame in stack {
        for slot in frame.local.iter().chain(&frame.op_stack) {
            if let StackFrameValue::Reference(id) = slot {
                refs.push(*id);
            }
        }
        refs.extend_from_slice(&frame.native_roots);
        if frame.throwable_id != 0 {
            refs.push(frame.throwable_id);
        }
    }
}

impl Roots {
    pub fn fork(&self) -> Self {
        Self {
            world: self.world.clone(),
            callers: Vec::new(),
            temporary: Vec::new(),
            depth: 0,
            active: false,
            seen: Default::default(),
        }
    }

    pub fn start(&mut self) {
        assert!(!self.active);
        self.world.resume(true);
        self.active = true;
    }

    pub fn finish(&mut self) {
        if self.active {
            let mut state = self.world.state.lock().unwrap();
            let id = thread::current().id();
            state.active.remove(&id);
            state.waiting.remove(&id);
            state.running -= 1;
            self.active = false;
            self.world.changed.notify_all();
        }
    }

    pub(crate) fn thread_traces(&self, stack: &[StackFrame], ids: &[u32]) -> Vec<Option<Vec<u64>>> {
        self.pause(stack, || {
            self.world.with_parked(|state| {
                ids.iter()
                    .map(|id| {
                        state
                            .parked
                            .values()
                            .find(|p| p.thread == *id)
                            .map(|p| p.trace.clone())
                    })
                    .collect()
            })
        })
    }

    pub(super) fn snapshot(
        &self,
        mut stack: &[StackFrame],
        compiled: Option<CompiledFrame>,
    ) -> Vec<u32> {
        let mut refs = self.temporary.clone();
        if let Some(frame) = compiled {
            if !frame.direct {
                let (top, callers) = stack.split_last().unwrap();
                stack = callers;
                refs.extend_from_slice(&top.native_roots);
                if top.throwable_id != 0 {
                    refs.push(top.throwable_id);
                }
            }
            refs.extend_from_slice(frame.refs);
        }
        scan(stack, &mut refs);
        for caller in &self.callers {
            scan(caller, &mut refs);
        }
        refs
    }

    pub(crate) fn needs_poll(&self) -> bool {
        self.world.requested.load(Ordering::Acquire)
            || self.world.handshake.load(Ordering::Acquire) != self.seen.get()
    }

    // 在指令之间暂停时，只有当前线程能写自己的帧。让 GC 改写快照，
    // 等所有搬迁完成后，由原线程把结果写回。Native 和阻塞调用始终固定引用。
    pub(crate) fn poll_slots(
        &self,
        stack: &mut [StackFrame],
        compiled: Option<CompiledFrame>,
    ) -> HashMap<u32, u32> {
        if !self.world.requested.load(Ordering::Acquire) || self.world.concurrent.get().is_some() {
            self.poll_with(stack, compiled);
            return HashMap::new();
        }
        self.pause_slots(stack, compiled, || ()).1
    }

    pub(crate) fn pause_slots<T>(
        &self,
        stack: &mut [StackFrame],
        compiled: Option<CompiledFrame>,
        wait: impl FnOnce() -> T,
    ) -> (T, HashMap<u32, u32>) {
        let old = self.snapshot(stack, compiled);
        let mut fixed = self.temporary.clone();
        for f in stack.iter() {
            fixed.extend_from_slice(&f.native_roots);
            fixed.push(f.throwable_id);
        }
        for caller in &self.callers {
            scan(caller, &mut fixed);
        }
        let (result, updated) = self.park(stack, compiled, Some(fixed), wait);
        let moved: HashMap<_, _> = old
            .into_iter()
            .zip(updated)
            .filter(|(a, b)| a != b)
            .collect();
        if !moved.is_empty() {
            let len = stack.len() - usize::from(compiled.is_some_and(|c| !c.direct));
            for frame in &mut stack[..len] {
                for slot in frame.local.iter_mut().chain(&mut frame.op_stack) {
                    if let StackFrameValue::Reference(id) = slot {
                        if let Some(&new) = moved.get(id) {
                            *id = new;
                        }
                    }
                }
            }
        }
        (result, moved)
    }

    #[cfg(test)]
    pub(crate) fn poll(&self, stack: &[StackFrame]) {
        self.poll_with(stack, None);
    }

    // 只在解释器栈已还原或机器码已提交引用映射时响应。
    pub(crate) fn poll_with(&self, stack: &[StackFrame], compiled: Option<CompiledFrame>) {
        if self.world.requested.load(Ordering::Acquire) {
            self.pause_with(stack, compiled, || ());
        }
        let epoch = self.world.handshake.load(Ordering::Acquire);
        if epoch == self.seen.get() {
            return;
        }
        let refs = if epoch.is_multiple_of(2) {
            self.snapshot(stack, compiled)
        } else {
            Vec::new()
        };
        let mut state = self.world.state.lock().unwrap();
        if self.world.handshake.load(Ordering::Relaxed) == epoch
            && state.waiting.remove(&thread::current().id())
        {
            state.snapshots.push(refs);
            self.world.changed.notify_all();
        }
        self.seen.set(epoch);
    }

    pub fn pause<T>(&self, stack: &[StackFrame], wait: impl FnOnce() -> T) -> T {
        self.pause_with(stack, None, wait)
    }

    pub(super) fn pause_with<T>(
        &self,
        stack: &[StackFrame],
        compiled: Option<CompiledFrame>,
        wait: impl FnOnce() -> T,
    ) -> T {
        self.park(stack, compiled, None, wait).0
    }

    pub(super) fn park<T>(
        &self,
        stack: &[StackFrame],
        compiled: Option<CompiledFrame>,
        fixed: Option<Vec<u32>>,
        wait: impl FnOnce() -> T,
    ) -> (T, Vec<u32>) {
        let refs = self.snapshot(stack, compiled);
        // 已经阻塞的线程不能再响应采样请求，只保留每帧的类、方法和调用位置。
        let thread = stack.last().map_or(0, |f| f.thread_object);
        let skip = usize::from(compiled.is_some_and(|f| !f.direct));
        let trace = compiled
            .map(|f| f.trace)
            .into_iter()
            .chain(
                stack
                    .iter()
                    .rev()
                    .skip(skip)
                    .chain(self.callers.iter().rev().flat_map(|s| s.iter().rev()))
                    .map(|f| {
                        ((f.class as u64) << 32)
                            | ((f.method_id as u64) << 16)
                            | f.instruction_pc as u16 as u64
                    }),
            )
            .collect();
        {
            let mut state = self.world.state.lock().unwrap();
            let id = thread::current().id();
            state.active.remove(&id);
            if state.waiting.remove(&id)
                && self
                    .world
                    .handshake
                    .load(Ordering::Relaxed)
                    .is_multiple_of(2)
            {
                state.snapshots.push(refs.clone());
            }
            state.parked.insert(
                thread::current().id(),
                Parked {
                    thread,
                    refs,
                    fixed,
                    trace,
                },
            );
            state.running -= usize::from(self.active);
            self.world.changed.notify_all();
        }
        // 即使宿主 I/O 发生 panic，也要先恢复计数，避免 Roots::drop 重复扣减。
        struct Resume<'a>(&'a Roots, &'a mut Vec<u32>);
        impl Drop for Resume<'_> {
            fn drop(&mut self) {
                *self.1 = self.0.world.resume(self.0.active).unwrap().refs;
            }
        }
        let mut refs = Vec::new();
        let resume = Resume(self, &mut refs);
        let result = wait();
        drop(resume);
        (result, refs)
    }
    pub fn enter(&mut self) -> usize {
        let base = self.temporary.len();
        self.depth += 1;
        base
    }

    pub fn leave(&mut self, base: usize) {
        self.temporary.truncate(base);
        self.depth -= 1;
    }
}
