use crate::{
    classfile::class::MethodInfo,
    common::{
        error::{Exception, Throwable},
        stack_frame::{create_stack_frame, StackFrame},
        value::StackFrameValue::{Int, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};

// 先取出参数，再由解释器公布 GC 根并进入等待。
#[derive(Debug)]
pub(crate) enum Pause {
    SynchronizedNative {
        method: std::sync::Arc<MethodInfo>,
        object: u32,
    },
    MonitorEnter(u32),
    Yield,
    Io(super::native_io::BlockingIo),
    WaitOrSleep {
        object: Option<u32>,
        millis: i64,
    },
    Park {
        absolute: bool,
        time: i64,
    },
}

fn receiver(frame: &mut StackFrame) -> Result<u32, Throwable> {
    match frame.pop_reference()? {
        Reference(id) => Ok(id),
        _ => Err(Exception::null_pointer("Null monitor").into()),
    }
}

pub(super) fn invoke(
    op: &str,
    frame: &mut StackFrame,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let id = frame.thread_object;
    match op {
        "start0" => {
            let child = receiver(frame)?;
            let fields = &space.classes[space.class_id("java/lang/Thread")].field_info;
            let daemon = heap.get_field_i8(child, fields["daemon"].offset) != 0;
            let owner =
                &space.classes[heap.get_object_class_id(child as usize)? as usize].class_name;
            let mut entry = space
                .get_method_from_root(owner, "run", "()V")
                .0
                .and_then(create_stack_frame)
                .ok_or_else(|| Exception::IllegalStateException("Missing Thread.run".into()))?;
            entry.store_local(0, Reference(child))?;
            let status = fields["threadStatus"].offset;
            heap.put_field_i32(child, status, 0x0005);
            if let Err(error) = space.threads.start(child, daemon, entry) {
                heap.put_field_i32(child, status, 0);
                return Err(error);
            }
        }
        "isAlive" => {
            let target = receiver(frame)?;
            frame
                .op_stack
                .push(Int((space.threads.state(target) != 0) as i32));
        }
        // Java 层已经保存优先级和名称，不修改宿主机线程调度。
        "setPriority0" => {
            frame.pop_int()?;
            receiver(frame)?;
        }
        "setNativeName" => {
            frame.pop_reference()?;
            receiver(frame)?;
        }
        "yield" => frame.pause = Some(Pause::Yield),
        "monitorEnter" | "monitorExit" | "tryMonitorEnter" => {
            let object = receiver(frame)?;
            frame.pop_reference()?; // Unsafe
            if op == "monitorExit" {
                space.threads.exit(id, object)?;
            } else if op == "tryMonitorEnter" {
                frame
                    .op_stack
                    .push(Int(space.threads.try_enter(id, object) as i32));
            } else {
                frame.pause = Some(Pause::MonitorEnter(object));
            }
        }
        "sleep" | "wait" => {
            let millis = frame.pop_long()?;
            let object = if op == "wait" {
                Some(receiver(frame)?)
            } else {
                None
            };
            frame.pause = Some(Pause::WaitOrSleep { object, millis });
        }
        "park" => {
            let time = frame.pop_long()?;
            let absolute = frame.pop_int()? != 0;
            frame.pop_reference()?; // Unsafe
            frame.pause = Some(Pause::Park { absolute, time });
        }
        "unpark" => {
            let target = frame.pop_reference()?;
            frame.pop_reference()?; // Unsafe
            if let Reference(thread) = target {
                space.threads.unpark(thread);
            }
        }
        "interrupt0" => space.threads.interrupt(receiver(frame)?),
        "isInterrupted" => {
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
