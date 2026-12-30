//! 调用需要解释器时，Java 帧本身就是暂停现场和 GC 根。
//! 只在正常返回后重入机器码。代码被换代或淘汰时，暂停的帧仍持有原版本。
use super::execute::{enter, Start};
use super::*;

pub(super) struct Point {
    pub entry: u32,
    pub pc: usize,
    pub next: usize,
    pub kinds: Box<[Kind]>,
}

pub(crate) struct ReturnAddress {
    pub(super) code: Arc<Compiled>,
    pub(super) site: Site,
    pub(super) index: usize,
}

impl fmt::Debug for ReturnAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ReturnAddress")
            .field(&self.site)
            .field(&self.next_pc())
            .finish()
    }
}

pub(super) fn save(
    frame: &mut StackFrame,
    code: &Arc<Compiled>,
    site: Site,
    frames: &[SavedFrame],
) {
    let pc = frames[0].instruction_pc;
    if let Ok(index) = code.continuations.binary_search_by_key(&pc, |p| p.pc) {
        frame.jit_return = Some(ReturnAddress {
            code: code.clone(),
            site,
            index,
        });
    }
}

impl ReturnAddress {
    pub(crate) fn next_pc(&self) -> usize {
        self.code.continuations[self.index].next
    }

    pub(crate) fn resume(
        self,
        stack: &mut Vec<StackFrame>,
        heap: &mut Heap,
        space: &mut Metaspace,
    ) -> Result<bool, Throwable> {
        let Some(jit) = space.jit.as_mut() else {
            return Ok(false);
        };
        let depth = stack.len();
        let frame = stack.last_mut().unwrap();
        let point = &self.code.continuations[self.index];
        if frame.instruction_pc != point.pc
            || depth + MAX_INLINE_DEPTH >= MAX_STACK_FRAMES
            || frame.local.len() + frame.op_stack.len() != point.kinds.len()
            || log::log_enabled!(log::Level::Trace)
        {
            return Ok(false);
        }
        for (i, (&kind, &value)) in point
            .kinds
            .iter()
            .zip(frame.local.iter().chain(&frame.op_stack))
            .enumerate()
        {
            if kind == Kind::Empty {
                continue;
            }
            if Kind::of(value) != Some(kind) {
                return Ok(false);
            }
            jit.slots[i] = slots::pack(value);
        }
        if let Some(stats) = &jit.stats {
            stats.lock().unwrap().continued += 1;
        }
        if jit.verbose
            && !self
                .code
                .resumed
                .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            eprintln!(
                "[jit] continued {}.{}{} pc={}",
                frame.class_name, frame.method_name, frame.descriptor, frame.pc
            );
        }
        frame.op_stack.clear();
        let mut jit = space.jit.take().unwrap();
        let result = enter(
            &mut jit,
            stack,
            heap,
            space,
            0,
            false,
            Start::Continue(self),
        );
        space.jit = Some(jit);
        result.map(|()| stack.len() < depth)
    }
}
