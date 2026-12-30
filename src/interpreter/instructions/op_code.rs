use super::{
    opcode_array::*, opcode_checkcast::*, opcode_compare::*, opcode_const::*, opcode_convert::*,
    opcode_dup::*, opcode_exception::*, opcode_field::*, opcode_goto::*, opcode_instanceof::*,
    opcode_invoke::*, opcode_invokedynamic::invokedynamic, opcode_ldc::*, opcode_load::*,
    opcode_math::*, opcode_new::*, opcode_nop::*, opcode_pop::*, opcode_push::*, opcode_return::*,
    opcode_static::*, opcode_store::*, opcode_swap::*, opcode_thread::*, opcode_wide,
};
use crate::{
    classfile::class::MethodAccessFlag,
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::Reference,
    },
    native::native_thread::Pause,
    runtime::{heap::Heap, metaspace::Metaspace, threads::Threads},
};
use std::sync::Arc;

pub(crate) fn do_opcode(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    metaspace: &mut Metaspace,
) -> Result<(), Throwable> {
    // native main 没有 Code，直接走普通 native 调用的加锁、挂起和异常分发路径。
    if let Some(entry) = stack.last().filter(|frame| frame.code.is_empty()) {
        let method = metaspace
            .classes
            .get(entry.class)
            .and_then(|class| class.method_info.get(entry.method_id as usize))
            .filter(|method| MethodAccessFlag::Native.is_set(method.access_flag))
            .ok_or_else(|| entry.verify_error("Missing opcode"))?
            .clone();
        let mut runtime = RuntimeAccess(heap, metaspace);
        let result = runtime.execute(stack, |stack, heap, space| {
            crate::native::native::run_native(&method, stack, heap, space)
        });
        return match result.and_then(|_| runtime.finish_call(stack)) {
            Ok(()) => _return(stack),
            Err(error) => runtime.dispatch(error, stack),
        };
    }
    // 静态初始化通常只执行一次，长循环仍需要按回跳次数触发 JIT。
    let jit = metaspace.jit.is_some();
    interpret(stack, RuntimeAccess(heap, metaspace), jit, false).map(|_| ())
}

// VM 回调 ClassLoader.loadClass，返回值交给发起解析的 Rust 代码。
pub(crate) fn call_loader(
    frame: StackFrame,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<Option<u32>, Throwable> {
    heap.roots.callers.push(std::mem::take(stack));
    let jit = space.jit.is_some();
    let result = interpret(&mut vec![frame], RuntimeAccess(heap, space), jit, true);
    *stack = heap.roots.callers.pop().unwrap();
    result
}

fn interpret(
    vm_stack: &mut Vec<StackFrame>,
    mut runtime: RuntimeAccess<'_>,
    jit: bool,
    return_mirror: bool,
) -> Result<Option<u32>, Throwable> {
    let mut budget = 0u8;
    let mut loops = crate::jit::LoopProfile::new();
    'outer: while !vm_stack.is_empty() {
        if budget == 0 {
            runtime.safepoint(vm_stack);
            if jit {
                runtime.1.sample_interpreter(vm_stack.last().unwrap());
            }
        }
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
        // 连续的栈内指令共用当前帧。调用、异常、OSR 和安全点都可能更换栈帧。
        let frame = &mut vm_stack[frame_index];
        let code = loop {
            budget = budget.wrapping_add(1);
            frame.instruction_pc = frame.pc;
            let Some(&code) = frame.code.get(frame.pc) else {
                let error = frame.verify_error("Missing opcode");
                runtime.dispatch(error, vm_stack)?;
                continue 'outer;
            };
            log::trace!(
                "{:x} {}.{}{} pc={}",
                code,
                frame.class_name,
                frame.method_name,
                frame.descriptor,
                frame.pc
            );
            let result = match code {
                0x00 => nop(frame),
                0x01 => aconst_null(frame),
                0x02 => iconst_m1(frame),
                0x03 => iconst_0(frame),
                0x04 => iconst_1(frame),
                0x05 => iconst_2(frame),
                0x06 => iconst_3(frame),
                0x07 => iconst_4(frame),
                0x08 => iconst_5(frame),
                0x09 => lconst_0(frame),
                0x0a => lconst_1(frame),
                0x0b => fconst_0(frame),
                0x0c => fconst_1(frame),
                0x0d => fconst_2(frame),
                0x0e => dconst_0(frame),
                0x0f => dconst_1(frame),
                0x10 => bipush(frame),
                0x11 => sipush(frame),
                0x12..=0x14 if cached_ldc(frame) => Ok(()),
                0x15..=0x2d => load(frame, code),
                0x36..=0x4e => store(frame, code),
                0x57 => pop(frame),
                0x58 => pop2(frame),
                0x59 => dup(frame),
                0x5a => dup_x1(frame),
                0x5b => dup_x2(frame),
                0x5c => dup2(frame),
                0x5d => dup2_x1(frame),
                0x5e => dup2_x2(frame),
                0x5f => swap(frame),
                0x60 => iadd(frame),
                0x61 => ladd(frame),
                0x62 => fadd(frame),
                0x63 => dadd(frame),
                0x64 => isub(frame),
                0x65 => lsub(frame),
                0x66 => fsub(frame),
                0x67 => dsub(frame),
                0x68 => imul(frame),
                0x69 => lmul(frame),
                0x6a => fmul(frame),
                0x6b => dmul(frame),
                0x6c => idiv(frame),
                0x6d => ldiv(frame),
                0x6e => fdiv(frame),
                0x6f => ddiv(frame),
                0x70 => irem(frame),
                0x71 => lrem(frame),
                0x72 => frem(frame),
                0x73 => drem(frame),
                0x74 => ineg(frame),
                0x75 => lneg(frame),
                0x76 => fneg(frame),
                0x77 => dneg(frame),
                0x78 => ishl(frame),
                0x79 => lshl(frame),
                0x7a => ishr(frame),
                0x7b => lshr(frame),
                0x7c => iushr(frame),
                0x7d => lushr(frame),
                0x7e => iand(frame),
                0x7f => land(frame),
                0x80 => ior(frame),
                0x81 => lor(frame),
                0x82 => ixor(frame),
                0x83 => lxor(frame),
                0x84 => iinc(frame),
                0x85 => i2l(frame),
                0x86 => i2f(frame),
                0x87 => i2d(frame),
                0x88 => l2i(frame),
                0x89 => l2f(frame),
                0x8a => l2d(frame),
                0x8b => f2i(frame),
                0x8c => f2l(frame),
                0x8d => f2d(frame),
                0x8e => d2i(frame),
                0x8f => d2l(frame),
                0x90 => d2f(frame),
                0x91 => i2b(frame),
                0x92 => i2c(frame),
                0x93 => i2s(frame),
                0x94 => lcmp(frame),
                0x95 => fcmpl(frame),
                0x96 => fcmpg(frame),
                0x97 => dcmpl(frame),
                0x98 => dcmpg(frame),
                0x99 => ifeq(frame),
                0x9a => ifne(frame),
                0x9b => iflt(frame),
                0x9c => ifge(frame),
                0x9d => ifgt(frame),
                0x9e => ifle(frame),
                0x9f => if_icmpeq(frame),
                0xa0 => if_icmpne(frame),
                0xa1 => if_icmplt(frame),
                0xa2 => if_icmpge(frame),
                0xa3 => if_icmpgt(frame),
                0xa4 => if_icmple(frame),
                0xa5 => if_acmpeq(frame),
                0xa6 => if_acmpne(frame),
                0xa7 => goto(frame),
                0xaa => tableswitch(frame),
                0xab => lookupswitch(frame),
                0xc4 => opcode_wide::wide(frame),
                0xc6 => ifnull(frame),
                0xc7 => ifnonnull(frame),
                0xc8 => goto_w(frame),
                _ => break code,
            };
            if let Err(error) = result {
                runtime.dispatch(error, vm_stack)?;
                continue 'outer;
            }
            if jit && matches!(code, 0x99..=0xa7 | 0xc6..=0xc8) {
                if matches!(code, 0x99..=0xa6) {
                    if let Some(branches) = &mut runtime.1.classes.branches {
                        let pc = frame.instruction_pc;
                        branches.record(frame.class, frame.method_id, pc, frame.pc != pc + 3);
                    }
                }
                if let Some(site) = loops.sample(frame, code) {
                    runtime.execute(vm_stack, |stack, heap, space| {
                        loops.execute(site, stack, heap, space)
                    })?;
                    runtime.safepoint(vm_stack);
                    continue 'outer;
                }
            }
            if budget == 0 {
                continue 'outer;
            }
        };
        let result = match code {
            0x12..=0x14 => runtime.execute(vm_stack, ldc),
            0x2e => runtime.execute(vm_stack, |stack, heap, space| iaload(stack, heap, space)),
            0x2f => runtime.execute(vm_stack, |stack, heap, space| laload(stack, heap, space)),
            0x30 => runtime.execute(vm_stack, |stack, heap, space| faload(stack, heap, space)),
            0x31 => runtime.execute(vm_stack, |stack, heap, space| daload(stack, heap, space)),
            0x32 => runtime.execute(vm_stack, |stack, heap, space| aaload(stack, heap, space)),
            0x33 => runtime.execute(vm_stack, |stack, heap, space| baload(stack, heap, space)),
            0x34 => runtime.execute(vm_stack, |stack, heap, space| caload(stack, heap, space)),
            0x35 => runtime.execute(vm_stack, |stack, heap, space| saload(stack, heap, space)),
            0x4f => runtime.execute(vm_stack, |stack, heap, space| iastore(stack, heap, space)),
            0x50 => runtime.execute(vm_stack, |stack, heap, space| lastore(stack, heap, space)),
            0x51 => runtime.execute(vm_stack, |stack, heap, space| fastore(stack, heap, space)),
            0x52 => runtime.execute(vm_stack, |stack, heap, space| dastore(stack, heap, space)),
            0x53 => runtime.execute(vm_stack, |stack, heap, space| aastore(stack, heap, space)),
            0x54 => runtime.execute(vm_stack, |stack, heap, space| bastore(stack, heap, space)),
            0x55 => runtime.execute(vm_stack, |stack, heap, space| castore(stack, heap, space)),
            0x56 => runtime.execute(vm_stack, |stack, heap, space| sastore(stack, heap, space)),
            0xac..=0xaf => return_value(vm_stack, code),
            0xb0 if frame_index == 0 && return_mirror => {
                return match vm_stack[0].pop_reference()? {
                    Reference(id) => Ok(Some(id)),
                    _ => Ok(None),
                };
            }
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
            0xbd => runtime.execute(vm_stack, anewarray),
            0xbe => runtime.execute(vm_stack, |stack, heap, _| arraylength(stack, heap)),
            0xbf => athrow(&mut vm_stack[frame_index]),
            0xc0 => runtime.execute(vm_stack, checkcast),
            0xc1 => runtime.execute(vm_stack, instanceof),
            0xc2 | 0xc3 => runtime.monitor(vm_stack, code == 0xc2),
            0xc5 => runtime.execute(vm_stack, multianewarray),
            _ => {
                Err(vm_stack[frame_index].verify_error(&format!("Unsupported opcode 0x{code:02x}")))
            }
        };
        // 调用可能挂起 native，返回可能回到等待装箱的反射调用者。
        let result = match code {
            0xac..=0xb1 | 0xb6..=0xba | 0xc2 | 0xc3
                if vm_stack.last().is_some_and(|f| {
                    f.jit_return.is_some() || f.pause.is_some() || f.callback.is_some()
                }) =>
            {
                result.and_then(|_| runtime.finish_call(vm_stack))
            }
            _ => result,
        };
        if let Err(error) = result {
            runtime.dispatch(error, vm_stack)?;
        }
    }
    Ok(None)
}

struct RuntimeAccess<'a>(&'a mut Heap, &'a mut Metaspace);

impl RuntimeAccess<'_> {
    fn pause<T>(&self, stack: &[StackFrame], wait: impl FnOnce() -> T) -> T {
        self.0.roots.pause(stack, wait)
    }

    fn safepoint(&self, stack: &mut [StackFrame]) {
        self.0.roots.poll_slots(stack, None);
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
        let base = self.0.roots.enter();
        let result = instruction(stack, self.0, self.1);
        self.0.roots.leave(base);
        result
    }

    fn dispatch(&mut self, error: Throwable, stack: &mut Vec<StackFrame>) -> Result<(), Throwable> {
        self.execute(stack, |stack, heap, space| {
            if let Throwable::JavaObject(id) = &error {
                heap.roots.temporary.push(*id);
            }
            crate::exception::dispatch(error, stack, heap, space)
        })
    }

    fn threads(&self) -> Arc<Threads> {
        self.1.threads.clone()
    }

    fn monitor(&mut self, stack: &mut [StackFrame], enter: bool) -> Result<(), Throwable> {
        let frame = stack.last().unwrap();
        let owner = frame.thread_object;
        let object = monitor_object(frame)?;
        let threads = self.threads();
        if enter {
            self.acquire(stack, &threads, owner, object);
        } else {
            threads.exit(owner, object)?;
        }
        let frame = stack.last_mut().unwrap();
        frame.op_stack.pop();
        frame.pc += 1;
        Ok(())
    }

    fn acquire(&self, stack: &[StackFrame], threads: &Threads, owner: u32, object: u32) {
        if !threads.try_enter(owner, object) {
            self.pause(stack, || threads.wait_enter(owner, object));
        }
    }

    fn method_guard(&self, stack: &[StackFrame], object: u32) -> MethodGuard {
        let threads = self.threads();
        let owner = stack.last().unwrap().thread_object;
        self.acquire(stack, &threads, owner, object);
        MethodGuard::held(threads, owner, object)
    }

    fn enter_method(&mut self, stack: &mut Vec<StackFrame>) -> Result<(), Throwable> {
        let frame = stack.last().unwrap();
        let object = match frame.method_lock {
            MethodLock::Instance => match frame.local[0] {
                Reference(id) => id,
                _ => return Err(Exception::null_pointer("Null receiver").into()),
            },
            MethodLock::Static => {
                let id = frame.class;
                self.execute(stack, |stack, heap, space| {
                    crate::utils::java::class_mirror(id, stack, heap, space)
                })?
            }
            _ => return Ok(()),
        };
        let guard = self.method_guard(stack, object);
        stack.last_mut().unwrap().method_lock = MethodLock::Held { _guard: guard };
        Ok(())
    }

    // 机器码可能直接返回给另一层已挂起的调用者，逐层处理，避免宿主栈递归。
    fn finish_call(&mut self, stack: &mut Vec<StackFrame>) -> Result<(), Throwable> {
        loop {
            self.resume(stack)?;
            let Some(frame) = stack.last_mut() else {
                return Ok(());
            };
            let Some(addr) = &frame.jit_return else {
                return Ok(());
            };
            // 刚从机器码退出时 invoke 还没有执行。
            if frame.pc != addr.next_pc() {
                return Ok(());
            }
            let addr = frame.jit_return.take().unwrap();
            self.safepoint(stack);
            let returned =
                self.execute(stack, |stack, heap, space| addr.resume(stack, heap, space))?;
            if !returned {
                return Ok(());
            }
        }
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
                let _guard = self.method_guard(stack, object);
                self.execute(stack, |stack, heap, space| {
                    crate::native::native::run_native_body(&method, stack, heap, space)
                })?;
                // 阻塞 I/O、sleep 和 wait 完成后才退出同步方法。出错时也由 guard 解锁。
                self.resume(stack)?;
            }
            Pause::MonitorEnter(object) => {
                let owner = stack.last().unwrap().thread_object;
                self.acquire(stack, &self.threads(), owner, object);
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
                self.pause(stack, || threads.park(owner, absolute, time))?;
            }
            Pause::WaitOrSleep { object, millis } => {
                let threads = self.threads();
                let owner = stack.last().unwrap().thread_object;
                self.pause(stack, || threads.wait_or_sleep(owner, object, millis))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classfile::class::{MethodAccessFlag, MethodInfo};
    use crate::common::{param::DataType, value::StackFrameValue::Int};
    use crate::runtime::vm::Vm;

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
            body: crate::classfile::class::MethodBody {
                class_name: owner.into(),
                method_name: name.into(),
                descriptor: desc.into(),
                ..Default::default()
            }
            .into(),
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
        let mut runtime = RuntimeAccess(&mut vm.heap, &mut vm.metaspace);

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
        let mut class = crate::classfile::class::Class::new();
        class.class_name = "java/lang/Thread".into();
        vm.metaspace.classes.push(class);
        vm.heap
            .put_into_class_constant_pool("java/lang/Thread".into(), object);
        let mut frame =
            StackFrame::new(0, 2, 0, vec![], "test".into(), "()V".into(), "Test".into());
        frame.thread_object = 7;
        let mut stack = vec![frame];
        let mut runtime = RuntimeAccess(&mut vm.heap, &mut vm.metaspace);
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
