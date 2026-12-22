use super::{
    opcode_array::*, opcode_checkcast::*, opcode_compare::*, opcode_const::*, opcode_convert::*,
    opcode_dup::*, opcode_exception::*, opcode_field::*, opcode_goto::*, opcode_instanceof::*,
    opcode_invoke::*, opcode_invokedynamic::invokedynamic, opcode_ldc::*, opcode_load::*,
    opcode_math::*, opcode_new::*, opcode_nop::*, opcode_pop::*, opcode_push::*, opcode_return::*,
    opcode_static::*, opcode_store::*, opcode_swap::*, opcode_thread::*, opcode_wide,
};
use crate::{
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::Reference,
    },
    memory::gc::World,
    native::native_thread::Pause,
    runtime::{heap::Heap, metaspace::Metaspace, threads::Threads, vm::Vm},
};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard};

// 保留旧入口的签名，所有线程都使用所属 Vm 的 GC 安全点。
pub fn do_opcode(
    stack: &mut Vec<StackFrame>,
    runtime: &Mutex<Vm>,
    _gate: &RwLock<()>,
) -> Result<(), Throwable> {
    let vm = runtime.lock().unwrap();
    let world = vm.heap.roots.world.clone();
    let jit = vm.metaspace.jit.is_some();
    drop(vm);
    run_shared(stack, runtime, &world, jit)
}

pub(crate) fn run_shared(
    stack: &mut Vec<StackFrame>,
    runtime: &Mutex<Vm>,
    world: &World,
    jit: bool,
) -> Result<(), Throwable> {
    let running = world.gate.read().unwrap();
    if let Some(frame) = stack.last() {
        world.threads.set_pending(frame.thread_object, None);
    }
    interpret(
        stack,
        RuntimeAccess::Shared {
            runtime,
            world,
            running: Some(running),
        },
        jit,
    )
}

pub(crate) fn do_nested(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    // 静态初始化通常只执行一次，长循环仍需要按回跳次数触发 JIT。
    let jit = metaspace.jit.is_some();
    interpret(stack, RuntimeAccess::Borrowed(heap, metaspace), jit)
}

fn interpret(
    vm_stack: &mut Vec<StackFrame>,
    mut runtime: RuntimeAccess<'_>,
    jit: bool,
) -> Result<(), Throwable> {
    let mut budget = 0u8;
    let mut loops = crate::jit::LoopProfile::new();
    while !vm_stack.is_empty() {
        if budget == 0 {
            runtime.safepoint(vm_stack);
        }
        budget = budget.wrapping_add(1);
        if matches!(
            vm_stack.last().unwrap().method_lock,
            MethodLock::Instance | MethodLock::Static
        ) {
            if let Err(error) = runtime.enter_method(vm_stack) {
                vm_stack.pop();
                runtime.dispatch(error, vm_stack)?;
                continue;
            }
        }
        let frame_index = vm_stack.len() - 1;
        vm_stack[frame_index].instruction_pc = vm_stack[frame_index].pc;
        let frame = &vm_stack[frame_index];
        let Some(&code) = frame.code.get(frame.pc) else {
            runtime.dispatch(frame.verify_error("Missing opcode"), vm_stack)?;
            continue;
        };
        log::trace!(
            "{:x} {}.{}{} pc={}",
            code,
            vm_stack[frame_index].class_name,
            vm_stack[frame_index].method_name,
            vm_stack[frame_index].descriptor,
            vm_stack[frame_index].pc
        );
        let result = match code {
            0x00 => nop(&mut vm_stack[frame_index]),
            0x01 => aconst_null(&mut vm_stack[frame_index]),
            0x02 => iconst_m1(&mut vm_stack[frame_index]),
            0x03 => iconst_0(&mut vm_stack[frame_index]),
            0x04 => iconst_1(&mut vm_stack[frame_index]),
            0x05 => iconst_2(&mut vm_stack[frame_index]),
            0x06 => iconst_3(&mut vm_stack[frame_index]),
            0x07 => iconst_4(&mut vm_stack[frame_index]),
            0x08 => iconst_5(&mut vm_stack[frame_index]),
            0x09 => lconst_0(&mut vm_stack[frame_index]),
            0x0a => lconst_1(&mut vm_stack[frame_index]),
            0x0b => fconst_0(&mut vm_stack[frame_index]),
            0x0c => fconst_1(&mut vm_stack[frame_index]),
            0x0d => fconst_2(&mut vm_stack[frame_index]),
            0x0e => dconst_0(&mut vm_stack[frame_index]),
            0x0f => dconst_1(&mut vm_stack[frame_index]),
            0x10 => bipush(&mut vm_stack[frame_index]),
            0x11 => sipush(&mut vm_stack[frame_index]),
            0x12..=0x14 if cached_ldc(&mut vm_stack[frame_index]) => Ok(()),
            0x12..=0x14 => runtime.execute(vm_stack, ldc),
            0x15..=0x2d => load(&mut vm_stack[frame_index], code),
            0x2e => runtime.execute(vm_stack, |stack, heap, space| iaload(stack, heap, space)),
            0x2f => runtime.execute(vm_stack, |stack, heap, space| laload(stack, heap, space)),
            0x30 => runtime.execute(vm_stack, |stack, heap, space| faload(stack, heap, space)),
            0x31 => runtime.execute(vm_stack, |stack, heap, space| daload(stack, heap, space)),
            0x32 => runtime.execute(vm_stack, |stack, heap, space| aaload(stack, heap, space)),
            0x33 => runtime.execute(vm_stack, |stack, heap, space| baload(stack, heap, space)),
            0x34 => runtime.execute(vm_stack, |stack, heap, space| caload(stack, heap, space)),
            0x35 => runtime.execute(vm_stack, |stack, heap, space| saload(stack, heap, space)),
            0x36..=0x4e => store(&mut vm_stack[frame_index], code),
            0x4f => runtime.execute(vm_stack, |stack, heap, space| iastore(stack, heap, space)),
            0x50 => runtime.execute(vm_stack, |stack, heap, space| lastore(stack, heap, space)),
            0x51 => runtime.execute(vm_stack, |stack, heap, space| fastore(stack, heap, space)),
            0x52 => runtime.execute(vm_stack, |stack, heap, space| dastore(stack, heap, space)),
            0x53 => runtime.execute(vm_stack, |stack, heap, space| aastore(stack, heap, space)),
            0x54 => runtime.execute(vm_stack, |stack, heap, space| bastore(stack, heap, space)),
            0x55 => runtime.execute(vm_stack, |stack, heap, space| castore(stack, heap, space)),
            0x56 => runtime.execute(vm_stack, |stack, heap, space| sastore(stack, heap, space)),
            0x57 => pop(&mut vm_stack[frame_index]),
            0x58 => pop2(&mut vm_stack[frame_index]),
            0x59 => dup(&mut vm_stack[frame_index]),
            0x5a => dup_x1(&mut vm_stack[frame_index]),
            0x5b => dup_x2(&mut vm_stack[frame_index]),
            0x5c => dup2(&mut vm_stack[frame_index]),
            0x5d => dup2_x1(&mut vm_stack[frame_index]),
            0x5e => dup2_x2(&mut vm_stack[frame_index]),
            0x5f => swap(&mut vm_stack[frame_index]),
            0x60 => iadd(&mut vm_stack[frame_index]),
            0x61 => ladd(&mut vm_stack[frame_index]),
            0x62 => fadd(&mut vm_stack[frame_index]),
            0x63 => dadd(&mut vm_stack[frame_index]),
            0x64 => isub(&mut vm_stack[frame_index]),
            0x65 => lsub(&mut vm_stack[frame_index]),
            0x66 => fsub(&mut vm_stack[frame_index]),
            0x67 => dsub(&mut vm_stack[frame_index]),
            0x68 => imul(&mut vm_stack[frame_index]),
            0x69 => lmul(&mut vm_stack[frame_index]),
            0x6a => fmul(&mut vm_stack[frame_index]),
            0x6b => dmul(&mut vm_stack[frame_index]),
            0x6c => idiv(&mut vm_stack[frame_index]),
            0x6d => ldiv(&mut vm_stack[frame_index]),
            0x6e => fdiv(&mut vm_stack[frame_index]),
            0x6f => ddiv(&mut vm_stack[frame_index]),
            0x70 => irem(&mut vm_stack[frame_index]),
            0x71 => lrem(&mut vm_stack[frame_index]),
            0x72 => frem(&mut vm_stack[frame_index]),
            0x73 => drem(&mut vm_stack[frame_index]),
            0x74 => ineg(&mut vm_stack[frame_index]),
            0x75 => lneg(&mut vm_stack[frame_index]),
            0x76 => fneg(&mut vm_stack[frame_index]),
            0x77 => dneg(&mut vm_stack[frame_index]),
            0x78 => ishl(&mut vm_stack[frame_index]),
            0x79 => lshl(&mut vm_stack[frame_index]),
            0x7a => ishr(&mut vm_stack[frame_index]),
            0x7b => lshr(&mut vm_stack[frame_index]),
            0x7c => iushr(&mut vm_stack[frame_index]),
            0x7d => lushr(&mut vm_stack[frame_index]),
            0x7e => iand(&mut vm_stack[frame_index]),
            0x7f => land(&mut vm_stack[frame_index]),
            0x80 => ior(&mut vm_stack[frame_index]),
            0x81 => lor(&mut vm_stack[frame_index]),
            0x82 => ixor(&mut vm_stack[frame_index]),
            0x83 => lxor(&mut vm_stack[frame_index]),
            0x84 => iinc(&mut vm_stack[frame_index]),
            0x85 => i2l(&mut vm_stack[frame_index]),
            0x86 => i2f(&mut vm_stack[frame_index]),
            0x87 => i2d(&mut vm_stack[frame_index]),
            0x88 => l2i(&mut vm_stack[frame_index]),
            0x89 => l2f(&mut vm_stack[frame_index]),
            0x8a => l2d(&mut vm_stack[frame_index]),
            0x8b => f2i(&mut vm_stack[frame_index]),
            0x8c => f2l(&mut vm_stack[frame_index]),
            0x8d => f2d(&mut vm_stack[frame_index]),
            0x8e => d2i(&mut vm_stack[frame_index]),
            0x8f => d2l(&mut vm_stack[frame_index]),
            0x90 => d2f(&mut vm_stack[frame_index]),
            0x91 => i2b(&mut vm_stack[frame_index]),
            0x92 => i2c(&mut vm_stack[frame_index]),
            0x93 => i2s(&mut vm_stack[frame_index]),
            0x94 => lcmp(&mut vm_stack[frame_index]),
            0x95 => fcmpl(&mut vm_stack[frame_index]),
            0x96 => fcmpg(&mut vm_stack[frame_index]),
            0x97 => dcmpl(&mut vm_stack[frame_index]),
            0x98 => dcmpg(&mut vm_stack[frame_index]),
            0x99 => ifeq(&mut vm_stack[frame_index]),
            0x9a => ifne(&mut vm_stack[frame_index]),
            0x9b => iflt(&mut vm_stack[frame_index]),
            0x9c => ifge(&mut vm_stack[frame_index]),
            0x9d => ifgt(&mut vm_stack[frame_index]),
            0x9e => ifle(&mut vm_stack[frame_index]),
            0x9f => if_icmpeq(&mut vm_stack[frame_index]),
            0xa0 => if_icmpne(&mut vm_stack[frame_index]),
            0xa1 => if_icmplt(&mut vm_stack[frame_index]),
            0xa2 => if_icmpge(&mut vm_stack[frame_index]),
            0xa3 => if_icmpgt(&mut vm_stack[frame_index]),
            0xa4 => if_icmple(&mut vm_stack[frame_index]),
            0xa5 => if_acmpeq(&mut vm_stack[frame_index]),
            0xa6 => if_acmpne(&mut vm_stack[frame_index]),
            0xa7 => goto(&mut vm_stack[frame_index]),
            0xaa => tableswitch(&mut vm_stack[frame_index]),
            0xab => lookupswitch(&mut vm_stack[frame_index]),
            0xac..=0xaf => return_value(vm_stack, code),
            0xb0 => runtime.execute(vm_stack, areturn),
            0xb1 => _return(vm_stack),
            0xb2 => runtime.execute(vm_stack, getstatic),
            0xb3 => runtime.execute(vm_stack, putstatic),
            0xb4 => runtime.execute(vm_stack, getfield),
            0xb5 => runtime.execute(vm_stack, putfield),
            0xb6 => runtime.execute(vm_stack, invokevirtual),
            0xb7 => runtime.execute(vm_stack, invokespecial),
            0xb8 => runtime.execute(vm_stack, invokestatic),
            0xb9 => runtime.execute(vm_stack, invokeinterface),
            0xba => runtime.execute(vm_stack, invokedynamic),
            0xbb => runtime.execute(vm_stack, _new),
            0xbc => runtime.execute(vm_stack, |stack, heap, space| newarray(stack, heap, space)),
            0xbd => runtime.execute(vm_stack, |stack, heap, space| anewarray(stack, heap, space)),
            0xbe => runtime.execute(vm_stack, |stack, heap, _| arraylength(stack, heap)),
            0xbf => athrow(&mut vm_stack[frame_index]),
            0xc0 => runtime.execute(vm_stack, |stack, heap, space| {
                checkcast(&mut stack[frame_index], heap, space)
            }),
            0xc1 => runtime.execute(vm_stack, |stack, heap, space| {
                instanceof(stack, heap, space)
            }),
            0xc2 | 0xc3 => runtime.monitor(vm_stack, code == 0xc2),
            0xc4 => opcode_wide::wide(&mut vm_stack[frame_index]),
            0xc5 => runtime.execute(vm_stack, |stack, heap, space| {
                multianewarray(stack, heap, space)
            }),
            0xc6 => ifnull(&mut vm_stack[frame_index]),
            0xc7 => ifnonnull(&mut vm_stack[frame_index]),
            0xc8 => goto_w(&mut vm_stack[frame_index]),
            _ => {
                Err(vm_stack[frame_index].verify_error(&format!("Unsupported opcode 0x{code:02x}")))
            }
        };
        // 调用可能挂起 native，返回可能回到等待装箱的反射调用者。
        let result = match code {
            0x99..=0xa7 | 0xc6..=0xc8 if jit && result.is_ok() => {
                if let Some(site) = loops.sample(&vm_stack[frame_index], code) {
                    runtime.execute(vm_stack, |stack, heap, space| {
                        loops.execute(site, stack, heap, space)
                    })?;
                    runtime.safepoint(vm_stack);
                }
                result
            }
            0xac..=0xb1 | 0xb6..=0xba => result.and_then(|_| runtime.resume(vm_stack)),
            _ => result,
        };
        if let Err(error) = result {
            runtime.dispatch(error, vm_stack)?;
        }
    }
    Ok(())
}

// init_class 会同步执行 <clinit>。嵌套解释器借用调用者已有的访问权，
// 不能在同一线程上再次获取同一把 Mutex。
enum RuntimeAccess<'a> {
    Shared {
        runtime: &'a Mutex<Vm>,
        world: &'a World,
        running: Option<RwLockReadGuard<'a, ()>>,
    },
    Borrowed(&'a mut Heap, &'a mut Metaspace),
}

impl<'a> RuntimeAccess<'a> {
    fn pause<T>(&mut self, stack: &mut Vec<StackFrame>, wait: impl FnOnce() -> T) -> T {
        match self {
            Self::Shared { world, running, .. } => world.pause(running, stack, wait),
            Self::Borrowed(..) => wait(),
        }
    }

    fn safepoint(&mut self, stack: &mut Vec<StackFrame>) {
        if let Self::Shared { world, .. } = self {
            if world.requested.load(std::sync::atomic::Ordering::Acquire) {
                self.pause(stack, std::thread::yield_now);
            }
        }
    }

    fn execute<T>(
        &mut self,
        stack: &mut Vec<StackFrame>,
        instruction: impl FnOnce(
            &mut Vec<StackFrame>,
            &mut Heap,
            &mut Metaspace,
        ) -> Result<T, Throwable>,
    ) -> Result<T, Throwable> {
        let run = |stack: &mut Vec<StackFrame>, heap: &mut Heap, space: &mut Metaspace| {
            // 只保护指令尚未放入 Java 栈的对象。完整的栈扫描在 GC 时进行。
            let base = heap.roots.enter();
            let result = instruction(stack, heap, space);
            heap.roots.leave(base);
            result
        };
        match self {
            Self::Borrowed(heap, space) => run(stack, heap, space),
            Self::Shared {
                runtime,
                world,
                running,
            } => {
                // 等待 Vm 锁时先交出栈，否则持锁的分配线程可能正等我们暂停。
                let mut guard = match runtime.try_lock() {
                    Ok(guard) => guard,
                    Err(std::sync::TryLockError::WouldBlock) => {
                        world.pause(running, stack, || runtime.lock().unwrap())
                    }
                    Err(std::sync::TryLockError::Poisoned(_)) => panic!("runtime lock poisoned"),
                };
                // 现在由 Vm 锁保护，分配器能直接读取当前栈。
                running.take();
                let Vm { heap, metaspace } = &mut *guard;
                let result = run(stack, heap, metaspace);
                *running = Some(world.gate.read().unwrap());
                result
            }
        }
    }

    fn dispatch(&mut self, error: Throwable, stack: &mut Vec<StackFrame>) -> Result<(), Throwable> {
        // athrow 已弹出异常对象。等待 Vm 锁时，GC 仍能从栈帧中找到它。
        if let (Throwable::JavaObject(id), Some(frame)) = (&error, stack.last_mut()) {
            frame.throwable_id = *id;
        }
        let owner = stack.last().map(|frame| frame.thread_object);
        let result = self.execute(stack, |stack, heap, space| {
            if let Throwable::JavaObject(id) = &error {
                heap.roots.temporary.push(*id);
                if let Some(frame) = stack.last_mut() {
                    frame.throwable_id = 0;
                }
            }
            crate::exception::dispatch(error, stack, heap, space)
        });
        if let (Self::Shared { world, .. }, Some(owner), Err(Throwable::JavaObject(id))) =
            (self, owner, &result)
        {
            world.threads.set_pending(owner, Some(*id));
        }
        result
    }

    fn threads(&self) -> Arc<Threads> {
        match self {
            Self::Shared { world, .. } => world.threads.clone(),
            Self::Borrowed(_, space) => space.threads.clone(),
        }
    }

    fn monitor(&mut self, stack: &mut Vec<StackFrame>, enter: bool) -> Result<(), Throwable> {
        let frame = stack.last().unwrap();
        let owner = frame.thread_object;
        let object = monitor_object(frame)?;
        let threads = self.threads();
        if enter {
            let nested = matches!(self, Self::Borrowed(..));
            self.pause(stack, || threads.enter(owner, object, nested))?;
        } else {
            threads.exit(owner, object)?;
        }
        let frame = stack.last_mut().unwrap();
        frame.op_stack.pop();
        frame.pc += 1;
        Ok(())
    }

    fn method_guard(
        &mut self,
        stack: &mut Vec<StackFrame>,
        object: u32,
    ) -> Result<MethodGuard, Throwable> {
        let threads = self.threads();
        let owner = stack.last().unwrap().thread_object;
        let nested = matches!(self, Self::Borrowed(..));
        self.pause(stack, || {
            MethodGuard::acquire(threads, owner, object, nested)
        })
    }

    fn enter_method(&mut self, stack: &mut Vec<StackFrame>) -> Result<(), Throwable> {
        let frame = stack.last().unwrap();
        let object = match frame.method_lock {
            MethodLock::Instance => match frame.local[0] {
                Reference(id) => id,
                _ => return Err(Exception::null_pointer("Null receiver").into()),
            },
            MethodLock::Static => {
                let name = frame.class_name.clone();
                self.execute(stack, |stack, heap, space| {
                    crate::utils::java::create_class_object(&name, stack, heap, space)
                })?
            }
            _ => return Ok(()),
        };
        let guard = self.method_guard(stack, object)?;
        stack.last_mut().unwrap().method_lock = MethodLock::Held { _guard: guard };
        Ok(())
    }

    fn resume(&mut self, stack: &mut Vec<StackFrame>) -> Result<(), Throwable> {
        let Some(frame) = stack.last_mut() else {
            return Ok(());
        };
        let Some(pause) = frame.pause.take() else {
            if let Some(crate::native::native_access::Callback::Reflect(ty)) = frame.callback.take()
            {
                return self.execute(stack, |stack, heap, space| {
                    crate::native::native_access::box_result(ty, stack, heap, space)
                });
            }
            return Ok(());
        };
        let index = stack.len() - 1;
        let result = self.resume_pause(stack, pause);
        if let Some(frame) = stack.get_mut(index) {
            frame.native_roots.clear();
        }
        result?;
        if stack.len() == index + 1 && stack[index].callback.is_some() {
            self.resume(stack)?;
        }
        Ok(())
    }

    fn resume_pause(&mut self, stack: &mut Vec<StackFrame>, pause: Pause) -> Result<(), Throwable> {
        match pause {
            Pause::SynchronizedNative { method, object } => {
                let _guard = self.method_guard(stack, object)?;
                self.execute(stack, |stack, heap, space| {
                    crate::native::native::run_native_body(&method, stack, heap, space)
                })?;
                // 阻塞 I/O、sleep 和 wait 完成后才退出同步方法。出错时也由 guard 解锁。
                self.resume(stack)?;
            }
            Pause::Yield => std::thread::yield_now(),
            Pause::Io(task) => {
                let completed = self.pause(stack, || task.run())?;
                self.execute(stack, |stack, heap, space| {
                    completed.apply(stack, heap, space)
                })?;
            }
            Pause::Park { absolute, time } => {
                let threads = self.threads();
                let owner = stack.last().unwrap().thread_object;
                let nested = matches!(self, Self::Borrowed(..));
                self.pause(stack, || threads.park(owner, absolute, time, nested))?;
            }
            Pause::WaitOrSleep { object, millis } => {
                if matches!(self, Self::Borrowed(..)) && object.is_some() {
                    return Err(Exception::UnsupportedOperationException(
                        "wait during nested class initialization".into(),
                    )
                    .into());
                }
                let threads = self.threads();
                let owner = stack.last().unwrap().thread_object;
                self.pause(stack, || threads.wait_or_sleep(owner, object, millis))?;
            }
        }
        Ok(())
    }
}

#[doc(hidden)]
#[expect(
    clippy::module_inception,
    reason = "兼容旧的 op_code::op_code::do_opcode 调用路径"
)]
pub mod op_code {
    pub use super::do_opcode;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classfile::class::{MethodAccessFlag, MethodInfo};
    use crate::common::{param::DataType, value::StackFrameValue::Int};

    // 给已绑定的方法加上 ACC_SYNCHRONIZED，验证执行函数体时确实持有锁。
    fn synchronized_native(owner: &str, name: &str, desc: &str, is_static: bool) -> MethodInfo {
        MethodInfo {
            access_flag: MethodAccessFlag::Native as u16
                | MethodAccessFlag::Synchronized as u16
                | if is_static {
                    MethodAccessFlag::Static as u16
                } else {
                    0
                },
            name_index: 0,
            descriptor_index: 0,
            attributes_count: 0,
            attributes: vec![],
            method_id: 0,
            class_id: 0,
            class_name: owner.into(),
            method_name: name.into(),
            descriptor: desc.into(),
            param: if is_static {
                vec![DataType::Reference("java/lang/Object".into())]
            } else {
                vec![]
            },
        }
    }

    #[test]
    fn synchronized_method_holds_receiver_until_frame_is_popped() {
        let mut vm = Vm::create();
        let threads = vm.metaspace.threads.clone();
        let object = vm.heap.create_basic_array(10, 1, 1).unwrap() as u32;
        let mut frame = StackFrame::new(
            0,
            0,
            1,
            vec![0xb1],
            "run".into(),
            "()V".into(),
            "Worker".into(),
        );
        frame.thread_object = 7;
        frame.local[0] = Reference(object);
        frame.method_lock = MethodLock::Instance;
        let mut stack = vec![frame];
        let mut runtime = RuntimeAccess::Borrowed(&mut vm.heap, &mut vm.metaspace);

        runtime.enter_method(&mut stack).unwrap();
        assert!(threads.holds(7, object));
        _return(&mut stack).unwrap();
        assert!(!threads.holds(7, object));
    }

    #[test]
    fn synchronized_native_holds_class_or_receiver_until_return() {
        let mut vm = Vm::create();
        let threads = vm.metaspace.threads.clone();
        let object = vm.heap.create_basic_array(10, 1, 1).unwrap() as u32;
        vm.heap
            .put_into_class_constant_pool("java/lang/Thread".into(), object);
        let mut frame =
            StackFrame::new(0, 2, 0, vec![], "test".into(), "()V".into(), "Test".into());
        frame.thread_object = 7;
        let mut stack = vec![frame];
        let mut runtime = RuntimeAccess::Borrowed(&mut vm.heap, &mut vm.metaspace);
        for method in [
            synchronized_native(
                "java/lang/Thread",
                "holdsLock",
                "(Ljava/lang/Object;)Z",
                true,
            ),
            synchronized_native("java/lang/Object", "notify", "()V", false),
        ] {
            stack[0].op_stack.push(Reference(object));
            runtime
                .execute(&mut stack, |stack, heap, space| {
                    crate::native::native::run_native(&method, stack, heap, space)
                })
                .unwrap();
            runtime.resume(&mut stack).unwrap();
            assert!(!threads.holds(7, object));
            if method.method_name == "holdsLock" {
                assert_eq!(stack[0].op_stack.pop(), Some(Int(1)));
            }
            assert!(stack[0].op_stack.is_empty());
        }
    }
}
