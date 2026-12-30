use crate::{interpreter::instructions::opcode_thread::MethodLock, native::native_thread::Pause};

use crate::classfile::class::{AttributeInfo, MethodAccessFlag, MethodBody, MethodInfo};
use crate::common::error::{JvmError, Throwable};
use std::{cell::RefCell, sync::Arc};

use super::{param::DataType, value::StackFrameValue as Value};

// 每个线程最多缓存 32 组空数组和只读字节码，不保留任何 Java 引用。
type FrameBuffers = (Vec<Value>, Vec<Value>, Arc<MethodBody>);

thread_local! {
    static FRAME_BUFFERS: RefCell<Vec<FrameBuffers>> = const { RefCell::new(Vec::new()) };
}

#[derive(Debug)]
pub struct StackFrame {
    pub pc: usize,
    pub local: Vec<Value>,
    pub op_stack: Vec<Value>,
    pub class: usize,
    pub method_id: u16,
    pub max_stack: u16,
    pub max_locals: u16,
    pub body: Arc<MethodBody>,
    pub(crate) last_numeric_ldc: Option<(usize, Value)>,

    // 所属 java.lang.Thread 的对象 ID。启动阶段未绑定时为 0。
    pub thread_object: u32,
    pub(crate) method_lock: MethodLock,
    // Native 已弹出参数，阻塞期间仍可能需要这些对象。
    pub(crate) native_roots: Vec<u32>,
    pub(crate) pause: Option<Pause>,
    // Native 回调 Java 后，返回值和异常要按原 Native 方法的约定交给调用者。
    pub(crate) callback: Option<crate::native::native_access::Callback>,

    // 调用指令已推进 pc，异常表匹配仍要用调用指令的起始位置。
    pub instruction_pc: usize,
    pub(crate) jit_return: Option<crate::jit::ReturnAddress>,
    pub throwable_id: u32,
}

// 保留指令里的 frame.code 和 frame.class_name 等只读访问。
impl std::ops::Deref for StackFrame {
    type Target = MethodBody;

    fn deref(&self) -> &MethodBody {
        &self.body
    }
}

impl StackFrame {
    // Native 入口没有 Java 调用者，用入口帧保存实参和异常栈需要的方法信息。
    pub(crate) fn native_entry(method: &MethodInfo, argument: Value) -> Self {
        let mut frame = Self::from_body(method.class_id as usize, 1, 0, &method.body);
        frame.method_id = method.method_id;
        frame.op_stack.push(argument);
        frame
    }

    pub fn new(
        class: usize,
        max_stack: u16,
        max_locals: u16,
        code: Vec<u8>,
        method_name: String,
        descriptor: String,
        class_name: String,
    ) -> StackFrame {
        let body = Arc::new(MethodBody {
            code,
            method_name,
            descriptor,
            class_name,
        });
        let mut frame = Self::from_body(class, max_stack, max_locals, &body);
        frame
            .local
            .resize(max_locals as usize, Value::Uninitialized);
        frame
    }

    #[inline(always)]
    fn from_body(class: usize, max_stack: u16, max_locals: u16, body: &Arc<MethodBody>) -> Self {
        let (mut local, op_stack, body) = match FRAME_BUFFERS.with_borrow_mut(Vec::pop) {
            // 同一个方法再次调用时直接接手上次的 Arc，省去两次原子计数。
            Some((local, stack, cached)) if Arc::ptr_eq(&cached, body) => (local, stack, cached),
            Some((local, stack, _)) => (local, stack, body.clone()),
            None => (Vec::new(), Vec::new(), body.clone()),
        };
        local.reserve(max_locals as usize);
        StackFrame {
            pc: 0,
            method_id: 0,
            class,
            local,
            op_stack,
            max_stack,
            max_locals,
            body,
            last_numeric_ldc: None,
            thread_object: 0,
            method_lock: MethodLock::None,
            native_roots: Vec::new(),
            pause: None,
            callback: None,
            instruction_pc: 0,
            jit_return: None,
            throwable_id: 0,
        }
    }

    // JLS 17.5.1。构造器正常或异常退出时冻结 final 字段，包含经该引用修改的内容。
    // 此后若发布对象，读到该引用的线程至少使用 Acquire。
    #[inline]
    pub(crate) fn freeze_constructor(&self) {
        if self.method_name == "<init>" {
            std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        }
    }

    #[inline(always)]
    pub(crate) fn pop_recycled(stack: &mut Vec<Self>) {
        const MAX_SLOTS: usize = 256;
        const MAX_BUFFERS: usize = 32;
        let mut frame = stack.pop().unwrap();
        if frame.local.capacity() + frame.op_stack.capacity() <= MAX_SLOTS {
            frame.local.clear();
            frame.op_stack.clear();
            FRAME_BUFFERS.with_borrow_mut(|buffers| {
                if buffers.len() < MAX_BUFFERS {
                    buffers.push((frame.local, frame.op_stack, frame.body));
                }
            });
        }
    }

    #[cold]
    pub fn verify_error(&self, reason: &str) -> Throwable {
        JvmError::VerifyError {
            class_name: self.class_name.clone(),
            bytecode_offset: self.instruction_pc as u32,
            verification_error: reason.into(),
            message: format!(
                "Invalid bytecode in {}{}",
                self.method_name, self.descriptor
            ),
        }
        .into()
    }

    // 操作数栈中一个 Value 就是一个值，包括 long 和 double。
    #[inline]
    pub(crate) fn operands<const N: usize>(&self) -> Result<&[Value; N], Throwable> {
        self.op_stack
            .last_chunk()
            .ok_or_else(|| self.verify_error("Operand stack underflow"))
    }

    #[inline]
    pub(crate) fn int_pair(&self) -> Result<(i32, i32), Throwable> {
        match self.operands()? {
            [Value::Int(a), Value::Int(b)] => Ok((*a, *b)),
            [a, b] => self.narrow_pair(*a, *b),
        }
    }

    #[cold]
    fn narrow_pair(&self, a: Value, b: Value) -> Result<(i32, i32), Throwable> {
        a.int_value()
            .zip(b.int_value())
            .ok_or_else(|| self.verify_error("Expected int"))
    }

    // 调用方已经用 operands 取过操作数。运算成功才写回，长度只改一次。
    #[inline]
    pub(crate) fn replace_pair(&mut self, result: Value) {
        let n = self.op_stack.len();
        self.op_stack[n - 2] = result;
        self.op_stack.truncate(n - 1);
        self.pc += 1;
    }

    #[inline]
    pub(crate) fn replace_top(&mut self, value: Value) {
        *self.op_stack.last_mut().unwrap() = value;
    }

    #[inline]
    pub fn pop_operand(&mut self) -> Result<Value, Throwable> {
        self.op_stack
            .pop()
            .ok_or_else(|| self.verify_error("Operand stack underflow"))
    }

    #[inline]
    pub fn pop_int(&mut self) -> Result<i32, Throwable> {
        self.pop_operand()?
            .int_value()
            .ok_or_else(|| self.verify_error("Expected int"))
    }

    #[inline]
    pub fn pop_long(&mut self) -> Result<i64, Throwable> {
        match self.pop_operand()? {
            Value::Long(n) => Ok(n),
            _ => Err(self.verify_error("Expected long")),
        }
    }

    #[inline]
    pub fn pop_float(&mut self) -> Result<f32, Throwable> {
        match self.pop_operand()? {
            Value::Float(n) => Ok(n),
            _ => Err(self.verify_error("Expected float")),
        }
    }

    #[inline]
    pub fn pop_double(&mut self) -> Result<f64, Throwable> {
        match self.pop_operand()? {
            Value::Double(n) => Ok(n),
            _ => Err(self.verify_error("Expected double")),
        }
    }

    #[inline]
    pub fn pop_reference(&mut self) -> Result<Value, Throwable> {
        match self.pop_operand()? {
            v @ (Value::Reference(_) | Value::Null) => Ok(v),
            _ => Err(self.verify_error("Expected reference")),
        }
    }

    // long 和 double 保留类型并占用两个槽，第二槽不能单独读。
    #[inline]
    pub(crate) fn store_local(&mut self, slot: usize, value: Value) -> Result<usize, Throwable> {
        let wide = matches!(value, Value::Long(_) | Value::Double(_));
        let end = slot + if wide { 2 } else { 1 };
        let Some(dest) = self.local.get_mut(slot..end) else {
            return Err(self.verify_error("Local variable index out of bounds"));
        };
        dest[0] = value;
        if wide {
            dest[1] = Value::WideTail;
        }
        Ok(end)
    }

    // Java 和 Native 共用调用前的检查，避免参数不足时误取其他类型的值。
    #[inline(always)]
    pub(crate) fn argument_slice(&self, method: &MethodInfo) -> Result<&[Value], Throwable> {
        let receiver = usize::from(!MethodAccessFlag::Static.is_set(method.access_flag));
        let start = self
            .op_stack
            .len()
            .checked_sub(receiver + method.param.len())
            .ok_or_else(|| self.verify_error("Missing invocation arguments"))?;
        let args = &self.op_stack[start..];
        if receiver != 0 && !matches!(args[0], Value::Reference(_)) {
            return Err(self.verify_error("Invalid receiver"));
        }
        Ok(args)
    }

    #[inline]
    pub(crate) fn arguments(&self, method: &MethodInfo) -> Result<&[Value], Throwable> {
        let args = self.argument_slice(method)?;
        let receiver = args.len() - method.param.len();
        for (param, &value) in method.param.iter().zip(&args[receiver..]) {
            if !argument_matches(param, value) {
                return Err(self.verify_error("Invalid invocation argument type"));
            }
        }
        Ok(args)
    }
}

#[inline]
fn argument_matches(param: &DataType, value: Value) -> bool {
    match param {
        DataType::Long => matches!(value, Value::Long(_)),
        DataType::Double => matches!(value, Value::Double(_)),
        DataType::Float => matches!(value, Value::Float(_)),
        DataType::Reference(_) | DataType::Array { .. } => {
            matches!(value, Value::Reference(_) | Value::Null)
        }
        DataType::Unknown => false,
        _ => value.int_value().is_some(),
    }
}

pub(crate) const MAX_STACK_FRAMES: usize = 1024;

// 普通调用和 native 回调 Java 都从这里入栈。栈满时保留调用者，交给异常分发处理。
pub(crate) fn push_stack_frame(
    stack: &mut Vec<StackFrame>,
    method: &MethodInfo,
) -> Result<(), Throwable> {
    if stack.len() >= MAX_STACK_FRAMES {
        let thread = std::thread::current();
        return Err(JvmError::stack_overflow(
            thread.name().unwrap_or("main"),
            stack.len(),
            "Stack overflow",
        )
        .into());
    }

    let caller = stack
        .last_mut()
        .ok_or_else(|| JvmError::class_format(&method.class_name, "Missing caller", None))?;
    let args = caller.argument_slice(method)?;
    let mut callee =
        frame_for_method(method).ok_or_else(|| caller.verify_error("Missing method code"))?;
    callee.thread_object = caller.thread_object;
    // 参数直接成为局部变量表的前缀。只有 long 和 double 需要额外的尾槽。
    let locals = &mut callee.local;
    let receiver = args.len() - method.param.len();
    if receiver != 0 {
        locals.push(args[0]);
    }
    for (param, &value) in method.param.iter().zip(&args[receiver..]) {
        if !argument_matches(param, value) {
            return Err(caller.verify_error("Invalid invocation argument type"));
        }
        locals.push(value);
        if matches!(value, Value::Long(_) | Value::Double(_)) {
            locals.push(Value::WideTail);
        }
    }
    if locals.len() > callee.max_locals as usize {
        return Err(callee.verify_error("Local variable index out of bounds"));
    }
    locals.resize(callee.max_locals as usize, Value::Uninitialized);
    caller.op_stack.truncate(caller.op_stack.len() - args.len());
    stack.push(callee);
    Ok(())
}

#[inline]
pub fn create_stack_frame(method_info: &MethodInfo) -> Option<StackFrame> {
    let mut frame = frame_for_method(method_info)?;
    frame
        .local
        .resize(frame.max_locals as usize, Value::Uninitialized);
    Some(frame)
}

#[inline(always)]
fn frame_for_method(method_info: &MethodInfo) -> Option<StackFrame> {
    for attr in &method_info.attributes {
        match attr {
            AttributeInfo::Code(code_attr) => {
                let mut frame = StackFrame::from_body(
                    method_info.class_id as usize,
                    code_attr.max_stack,
                    code_attr.max_locals,
                    &code_attr.body,
                );
                frame.method_id = method_info.method_id;
                if MethodAccessFlag::Synchronized.is_set(method_info.access_flag) {
                    frame.method_lock = if !MethodAccessFlag::Static.is_set(method_info.access_flag)
                    {
                        MethodLock::Instance
                    } else {
                        MethodLock::Static
                    };
                }
                return Some(frame);
            }
            _ => continue,
        }
    }
    None
}
