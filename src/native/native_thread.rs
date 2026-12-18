use crate::{
    classfile::class::MethodInfo,
    common::{
        error::{Exception, Throwable},
        stack_frame::{create_stack_frame, StackFrame},
        value::StackFrameValue::{Int, Reference},
    },
    runtime::metaspace::Metaspace,
};

// 先在运行时锁内取出参数，再由解释器在锁外等待。
#[derive(Debug)]
pub(crate) enum Pause {
    SynchronizedNative { method: Box<MethodInfo>, object: u32 },
    Yield,
    Io(super::native_io::BlockingIo),
    Park { object: Option<u32>, millis: i64 },
}

fn receiver(frame: &mut StackFrame) -> Result<u32, Throwable> {
    match frame.op_stack.pop() {
        Some(Reference(id)) => Ok(id),
        _ => Err(Exception::null_pointer("Null monitor").into()),
    }
}

pub(super) fn invoke(
    op: &str,
    frame: &mut StackFrame,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let id = frame.thread_object;
    match op {
        "start0" => {
            let daemon = frame.pop_int()? != 0;
            let child = receiver(frame)?;
            let mut entry = space
                .get_method_from_pool(&"java/lang/Thread".into(), &"execute".into(), &"()V".into())
                .and_then(create_stack_frame)
                .ok_or_else(|| Exception::IllegalStateException("Missing Thread.execute".into()))?;
            entry.local[0] = Reference(child);
            space.threads.start(child, daemon, entry)?;
        }
        "state0" => {
            let target = receiver(frame)?;
            frame.op_stack.push(Int(space.threads.state(target)));
        }
        "yield" => frame.pause = Some(Pause::Yield),
        "sleep" | "wait" => {
            let millis = frame.pop_long()?;
            let object = if op == "wait" {
                Some(receiver(frame)?)
            } else {
                None
            };
            frame.pause = Some(Pause::Park { object, millis });
        }
        "interrupt0" => space.threads.interrupt(receiver(frame)?),
        "interrupted0" => {
            let clear = frame.pop_int()? != 0;
            let target = receiver(frame)?;
            frame
                .op_stack
                .push(Int(space.threads.interrupted(target, clear) as i32));
        }
        "holdsLock" => {
            let object = receiver(frame)?;
            frame
                .op_stack
                .push(Int(space.threads.holds(id, object) as i32));
        }
        "notify" | "notifyAll" => space
            .threads
            .notify(id, receiver(frame)?, op == "notifyAll")?,
        _ => unreachable!(),
    }
    Ok(())
}
