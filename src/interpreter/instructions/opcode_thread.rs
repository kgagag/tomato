use std::sync::Arc;

use crate::{
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue,
    },
    runtime::threads::Threads,
};

#[derive(Debug)]
pub(crate) enum MethodLock {
    None,
    Instance,
    Static,
    Held { _guard: MethodGuard },
}

// synchronized 方法的监视器跟随栈帧。正常返回和异常展开都会销毁该帧。
#[derive(Debug)]
pub(crate) struct MethodGuard {
    threads: Arc<Threads>,
    owner: u32,
    object: u32,
}

impl MethodGuard {
    pub(crate) fn acquire(
        threads: Arc<Threads>,
        owner: u32,
        object: u32,
        nested: bool,
    ) -> Result<Self, Throwable> {
        threads.enter(owner, object, nested)?;
        Ok(Self {
            threads,
            owner,
            object,
        })
    }
}

impl Drop for MethodGuard {
    fn drop(&mut self) {
        let _ = self.threads.exit(self.owner, self.object);
    }
}

pub(crate) fn enter_method(
    frame: &mut StackFrame,
    object: u32,
    threads: Arc<Threads>,
    nested: bool,
) -> Result<(), Throwable> {
    frame.method_lock = MethodLock::Held {
        _guard: MethodGuard::acquire(threads, frame.thread_object, object, nested)?,
    };
    Ok(())
}

pub(crate) fn monitor(
    frame: &mut StackFrame,
    threads: &Threads,
    enter: bool,
    nested: bool,
) -> Result<(), Throwable> {
    match frame.op_stack.pop() {
        Some(StackFrameValue::Reference(object)) => {
            if enter {
                threads.enter(frame.thread_object, object, nested)?;
            } else {
                threads.exit(frame.thread_object, object)?;
            }
            frame.pc += 1;
            Ok(())
        }
        Some(StackFrameValue::Null) => Err(Exception::null_pointer("Null monitor").into()),
        _ => Err(JvmError::class_format(
            &frame.class_name,
            "Monitor instruction requires a reference",
            Some(frame.pc as u32),
        )
        .into()),
    }
}
