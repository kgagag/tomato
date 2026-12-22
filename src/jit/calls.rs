//! 大方法之间按方法编号调用。缓存只在解释器中替换，本次执行期间保持只读。
use super::{Exit, Kind, MethodIndex, Runtime, SavedFrame, Site, State, SLOTS};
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
    pub exit: &'a Exit,
    pub fuel: u64,
    values: Vec<u64>,
}

impl Runtime<'_> {
    pub(super) fn call(
        &mut self,
        heap: &mut Heap,
        slots: &mut [u64; SLOTS + 1],
        target: MethodIndex,
        input: &[Kind],
        result: Option<Kind>,
    ) -> Option<()> {
        if self.links_left == 0 || self.calls_left < 2 {
            return None;
        }
        let State::Compiled(slot) = *self
            .methods
            .get(target.class_id as usize)?
            .get(target.method_id as usize)?
        else {
            return None;
        };
        let cached = self.cache.get(slot)?;
        let code = &cached.code;
        if cached.site != Site::Method(target) || code.input != input {
            return None;
        }
        // 被调方法有自己的字段、分配和调用记录。跨方法时暂时关闭独立的自递归路径。
        let previous = std::mem::replace(&mut self.operations, &code.operations);
        let depth = std::mem::take(&mut self.recursion_left);
        self.links_left -= 1;
        self.calls_left -= 1;
        // SAFETY: 当前线程的缓存持有所有在用入口的 Arc。已核对参数槽，机器码不会触发 GC 或淘汰代码。
        let id = unsafe { (code.entry)(slots.as_mut_ptr(), heap, self) } as usize;
        self.links_left += 1;
        self.recursion_left = depth;
        self.operations = previous;

        let exit = &code.exits[id];
        let len = match exit {
            Exit::Resume(frames, _) => frames.iter().map(|f| f.kinds.len()).sum(),
            Exit::Return(_, _, kind) => {
                if *kind == result && self.valid_return(target, *kind, slots[0], heap) {
                    return Some(());
                }
                // 交回原来的 return 指令处理不合法的返回值。
                usize::from(kind.is_some())
            }
        };
        self.pending.push(Pending {
            target,
            exit,
            fuel: slots[SLOTS],
            values: slots[..len].to_vec(),
        });
        None
    }

    fn valid_return(
        &self,
        target: MethodIndex,
        kind: Option<Kind>,
        value: u64,
        heap: &Heap,
    ) -> bool {
        if kind != Some(Kind::Ref) || value == 0 {
            return true;
        }
        let method = self.space.method_at(target);
        method.descriptor.rsplit_once(')').is_some_and(|(_, ty)| {
            opcode_instanceof::matches_descriptor(value as u32, ty, heap, self.space)
                .unwrap_or(false)
        })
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
        match self.exit {
            Exit::Resume(frames, _) => restore(stack, space, frames, &self.values),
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
