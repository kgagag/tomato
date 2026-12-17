pub mod op_code {
    use opcode_array::*;
    use opcode_checkcast::*;
    use opcode_compare::*;
    use opcode_const::*;
    use opcode_convert::*;
    use opcode_dup::*;
    use opcode_exception::*;
    use opcode_field::*;
    use opcode_goto::*;
    use opcode_instanceof::*;
    use opcode_invoke::*;
    use opcode_invokedynamic::invokedynamic;
    use opcode_ldc::*;
    use opcode_load::*;
    use opcode_math::*;
    use opcode_new::*;
    use opcode_nop::*;
    use opcode_pop::*;
    use opcode_push::*;
    use opcode_return::*;
    use opcode_static::*;
    use opcode_store::*;
    use opcode_swap::*;
    use opcode_thread::*;

    use crate::common::{error::{Exception, Throwable}, value::StackFrameValue::Reference};
    use crate::native::native_thread::Pause;
    use crate::common::stack_frame::StackFrame;
    use crate::interpreter::instructions::*;
    use crate::runtime::{heap::Heap, metaspace::Metaspace, vm::Vm};
    use std::sync::{Mutex, RwLock, RwLockReadGuard};

    // init_class 会同步执行 <clinit>。嵌套解释器借用调用者已有的访问权，
    // 不能在同一线程上再次获取同一把 Mutex。
    enum RuntimeAccess<'a> {
        Shared {
            runtime: &'a Mutex<Vm>,
            gate: &'a RwLock<()>,
            running: Option<RwLockReadGuard<'a, ()>>,
        },
        Borrowed(&'a mut Heap, &'a mut Metaspace),
    }

    impl<'a> RuntimeAccess<'a> {
        // 纯计算循环也必须让出读锁。这里不读堆大小，只有分配器能请求 GC。
        fn safepoint(&mut self, renew: bool) {
            if let Self::Shared { gate, running, .. } = self {
                if renew || running.is_none() {
                    running.take();
                    *running = Some(gate.read().expect("GC safepoint poisoned"));
                }
            }
        }

        fn with<T>(&mut self, f: impl FnOnce(&mut Heap, &mut Metaspace) -> T) -> T {
            match self {
                Self::Shared { runtime, running, .. } => {
                    // 等待 Vm 锁前必须先放开读锁。分配者持有 Vm 锁等待 GC 写锁。
                    running.take();
                    let mut guard = runtime.lock().expect("runtime lock poisoned");
                    let Vm { heap, metaspace } = &mut *guard;
                    f(heap, metaspace)
                }
                Self::Borrowed(heap, metaspace) => f(heap, metaspace),
            }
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
                    self.execute(stack, |stack, heap, space| crate::utils::java::create_class_object(
                        &name, stack, heap, space,
                    ))?
                }
                _ => return Ok(()),
            };
            let threads = self.with(|_, space| space.threads.clone());
            enter_method(stack.last_mut().unwrap(), object, threads, matches!(self, Self::Borrowed(..)))
        }

        fn resume(&mut self, frame: &mut StackFrame, pause: Pause) -> Result<(), Throwable> {
            match pause {
                Pause::Yield => std::thread::yield_now(),
                Pause::Io(task) => {
                    let completed = task.run()?;
                    self.with(|heap, _| completed.apply(frame, heap));
                }
                Pause::Park { object, millis } => {
                    if matches!(self, Self::Borrowed(..)) && object.is_some() {
                        return Err(Exception::UnsupportedOperationException(
                            "wait during nested class initialization".into()).into());
                    }
                    let threads = self.with(|_, space| space.threads.clone());
                    threads.park(frame.thread_object, object, millis)?;
                }
            }
            Ok(())
        }

        fn execute<T>(
            &mut self,
            stack: &mut Vec<StackFrame>,
            instruction: impl FnOnce(&mut Vec<StackFrame>, &mut Heap, &mut Metaspace) -> Result<T, Throwable>,
        ) -> Result<T, Throwable> {
            let outer = matches!(self, Self::Shared { .. });
            let id = stack.last().map_or(0, |f| f.thread_object);
            self.with(|heap, space| {
                let base = heap.roots.enter(stack);
                if outer {
                    // 本线程当前栈已在临时根中，清空上次快照，避免保留已弹出的引用。
                    if let Some(refs) = heap.roots.stacks.get_mut(&id) {
                        refs.clear();
                    }
                }
                let result = instruction(stack, heap, space);
                if outer {
                    heap.roots.publish(id, stack, result.as_ref().err(), base);
                }
                heap.roots.leave(base);
                result
            })
        }

        fn dispatch(&mut self, error: Throwable, stack: &mut Vec<StackFrame>) -> Result<(), Throwable> {
            self.execute(stack, |stack, heap, space| {
                if let Throwable::JavaObject(id) = &error {
                    heap.roots.temporary.push(*id);
                }
                crate::exception::dispatch(error, stack, heap, space)
            })
        }
    }

    pub fn do_opcode(stack: &mut Vec<StackFrame>, runtime: &Mutex<Vm>, gate: &RwLock<()>) -> Result<(), Throwable> {
        interpret(stack, RuntimeAccess::Shared { runtime, gate, running: None })
    }

    pub(crate) fn do_nested(
        stack: &mut Vec<StackFrame>,
        heap: &mut Heap,
        metaspace: &mut Metaspace,
    ) -> Result<(), Throwable> {
        interpret(stack, RuntimeAccess::Borrowed(heap, metaspace))
    }

    fn interpret(
        vm_stack: &mut Vec<StackFrame>,
        mut runtime: RuntimeAccess<'_>,
    ) -> Result<(), Throwable> {
        let mut budget = 0u8;
        while !vm_stack.is_empty() {
            runtime.safepoint(budget == 0);
            budget = budget.wrapping_add(1);
            if matches!(vm_stack.last().unwrap().method_lock, MethodLock::Instance | MethodLock::Static) {
                if let Err(error) = runtime.enter_method(vm_stack) {
                    vm_stack.pop();
                    runtime.dispatch(error, vm_stack)?;
                    continue;
                }
            }
            let frame_index = vm_stack.len() - 1;
            vm_stack[frame_index].instruction_pc = vm_stack[frame_index].pc;
            let code = vm_stack[frame_index].code[vm_stack[frame_index].pc];
            //let frame: &mut StackFrame = &mut vm_stack[frame_index];

            //println!("{:x}--{}--{:?}--{:?}--{:?}--opstack:{:?}--local:{:?}",code,frame.pc,frame.class_name,frame.method_name,frame.descriptor,frame.op_stack,frame.local);
            // println!(
            //     "{:x}--{}--{:?}--{:?}--{:?}",
            //     code, frame.pc, frame.class_name, frame.method_name, frame.descriptor
            // );
            // if code == 0xbb || code == 0xbc || code == 0xbd || code == 0xc5 {
            //     full_gc();
            // }
            log::trace!("{:x} {}.{}{} pc={}", code, vm_stack[frame_index].class_name,
                vm_stack[frame_index].method_name, vm_stack[frame_index].descriptor,
                vm_stack[frame_index].pc);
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
                0x12 | 0x13 => runtime.execute(vm_stack, ldc),
                0x14 => runtime.execute(vm_stack, ldc2_w),
                0x15 => iload(&mut vm_stack[frame_index]),
                0x16 => lload(&mut vm_stack[frame_index]),
                0x17 => fload(&mut vm_stack[frame_index]),
                0x18 => dload(&mut vm_stack[frame_index]),
                0x19 => aload(&mut vm_stack[frame_index]),
                0x1a => iload_0(&mut vm_stack[frame_index]),
                0x1b => iload_1(&mut vm_stack[frame_index]),
                0x1c => iload_2(&mut vm_stack[frame_index]),
                0x1d => iload_3(&mut vm_stack[frame_index]),
                0x1e => lload_0(&mut vm_stack[frame_index]),
                0x1f => lload_1(&mut vm_stack[frame_index]),
                0x20 => lload_2(&mut vm_stack[frame_index]),
                0x21 => lload_3(&mut vm_stack[frame_index]),
                0x22 => fload_0(&mut vm_stack[frame_index]),
                0x23 => fload_1(&mut vm_stack[frame_index]),
                0x24 => fload_2(&mut vm_stack[frame_index]),
                0x25 => fload_3(&mut vm_stack[frame_index]),
                0x26 => dload_0(&mut vm_stack[frame_index]),
                0x27 => dload_1(&mut vm_stack[frame_index]),
                0x28 => dload_2(&mut vm_stack[frame_index]),
                0x29 => dload_3(&mut vm_stack[frame_index]),
                0x2a => aload_0(&mut vm_stack[frame_index]),
                0x2b => aload_1(&mut vm_stack[frame_index]),
                0x2c => aload_2(&mut vm_stack[frame_index]),
                0x2d => aload_3(&mut vm_stack[frame_index]),
                0x2e => runtime.execute(vm_stack, iaload),
                0x2f => runtime.execute(vm_stack, laload),
                0x30 => runtime.execute(vm_stack, faload),
                0x31 => runtime.execute(vm_stack, daload),
                0x32 => runtime.execute(vm_stack, aaload),
                0x33 => runtime.execute(vm_stack, baload),
                0x34 => runtime.execute(vm_stack, caload),
                0x35 => runtime.execute(vm_stack, saload),
                0x36 => istore(&mut vm_stack[frame_index]),
                0x37 => lstore(&mut vm_stack[frame_index]),
                0x38 => fstore(&mut vm_stack[frame_index]),
                0x39 => dstore(&mut vm_stack[frame_index]),
                0x3a => astore(&mut vm_stack[frame_index]),
                0x3b => istore_0(&mut vm_stack[frame_index]),
                0x3c => istore_1(&mut vm_stack[frame_index]),
                0x3d => istore_2(&mut vm_stack[frame_index]),
                0x3e => istore_3(&mut vm_stack[frame_index]),
                0x3f => lstore_0(&mut vm_stack[frame_index]),
                0x40 => lstore_1(&mut vm_stack[frame_index]),
                0x41 => lstore_2(&mut vm_stack[frame_index]),
                0x42 => lstore_3(&mut vm_stack[frame_index]),
                0x43 => fstore_0(&mut vm_stack[frame_index]),
                0x44 => fstore_1(&mut vm_stack[frame_index]),
                0x45 => fstore_2(&mut vm_stack[frame_index]),
                0x46 => fstore_3(&mut vm_stack[frame_index]),
                0x47 => dstore_0(&mut vm_stack[frame_index]),
                0x48 => dstore_1(&mut vm_stack[frame_index]),
                0x49 => dstore_2(&mut vm_stack[frame_index]),
                0x4a => dstore_3(&mut vm_stack[frame_index]),
                0x4b => astore_0(&mut vm_stack[frame_index]),
                0x4c => astore_1(&mut vm_stack[frame_index]),
                0x4d => astore_2(&mut vm_stack[frame_index]),
                0x4e => astore_3(&mut vm_stack[frame_index]),
                0x4f => runtime.execute(vm_stack, iastore),
                0x50 => runtime.execute(vm_stack, lastore),
                0x51 => runtime.execute(vm_stack, fastore),
                0x52 => runtime.execute(vm_stack, dastore),
                0x53 => runtime.execute(vm_stack, aastore),
                0x54 => runtime.execute(vm_stack, bastore),
                0x55 => runtime.execute(vm_stack, castore),
                0x56 => runtime.execute(vm_stack, sastore),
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
                // 0xa8 => jsr(&mut vm_stack[frame_index]),
                // 0xa9 => ret(&mut vm_stack[frame_index]),
                0xaa => tableswitch(&mut vm_stack[frame_index]),
                0xab => lookupswitch(&mut vm_stack[frame_index]),
                0xac => ireturn(vm_stack),
                0xad => lreturn(vm_stack),
                0xae => freturn(vm_stack),
                0xaf => dreturn(vm_stack),
                0xb0 => areturn(vm_stack),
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
                0xbc => runtime.execute(vm_stack, newarray),
                0xbd => runtime.execute(vm_stack, anewarray),
                0xbe => runtime.with(|heap, _| arraylength(vm_stack, heap)),
                0xbf => athrow(&mut vm_stack[frame_index]),
                0xc0 => runtime.with(|heap, space| checkcast(&mut vm_stack[frame_index], heap, space)),
                0xc1 => runtime.execute(vm_stack, instanceof),
                0xc2 | 0xc3 => {
                    let threads = runtime.with(|_, space| space.threads.clone());
                    monitor(&mut vm_stack[frame_index], &threads, code == 0xc2,
                            matches!(runtime, RuntimeAccess::Borrowed(..)))
                }
                0xc4 => opcode_wide::wide(&mut vm_stack[frame_index]),
                0xc5 => runtime.execute(vm_stack, multianewarray),
                0xc6 => ifnull(&mut vm_stack[frame_index]),
                0xc7 => ifnonnull(&mut vm_stack[frame_index]),
                0xc8 => goto_w(&mut vm_stack[frame_index]),
                // 0xc9 => jsr_w(&mut vm_stack[frame_index]),
                _ => {
                    // 处理未知指令的情况，可以抛出错误或执行默认操作
                    panic!("Unknown instruction code: 0x{:02X}", code);
                }
            };
            let result = result.and_then(|_| {
                if let Some(frame) = vm_stack.last_mut() {
                    if let Some(pause) = frame.pause.take() {
                        return runtime.resume(frame, pause);
                    }
                }
                Ok(())
            });
            if let Err(error) = result {
                runtime.dispatch(error, vm_stack)?;
            }
        }
        Ok(())
    }
}
