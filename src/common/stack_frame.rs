use crate::{interpreter::instructions::opcode_thread::MethodLock, native::native_thread::Pause};

use crate::classfile::class::{AttributeInfo, MethodAccessFlag, MethodInfo};
use crate::common::error::{JvmError, Throwable};

use super::{param::DataType, value::StackFrameValue as Value};

#[derive(Debug)]
pub struct StackFrame {
    pub pc: usize,
    pub local: Vec<Value>,
    pub op_stack: Vec<Value>,
    pub class: usize,
    pub max_stack: u16,
    pub max_locals: u16,
    pub code: Vec<u8>,

    // 所属 java.lang.Thread 的对象 ID。启动阶段未绑定时为 0。
    pub thread_object: u32,
    pub(crate) method_lock: MethodLock,
    // Native 已弹出参数，阻塞期间仍可能需要这些对象。
    pub(crate) native_roots: Vec<u32>,
    pub(crate) pause: Option<Pause>,
    // Native 回调 Java 后，返回值和异常要按原 Native 方法的约定交给调用者。
    pub(crate) callback: Option<crate::native::native_access::Callback>,

    pub method_name: String,
    pub descriptor: String,
    pub class_name: String,

    // 调用指令已推进 pc，异常表匹配仍要用调用指令的起始位置。
    pub instruction_pc: usize,
    pub throwable_id: u32,
}

impl StackFrame {
    pub fn new(
        class: usize,
        max_stack: u16,
        max_locals: u16,
        code: Vec<u8>,
        method_name: String,
        descriptor: String,
        class_name: String,
    ) -> StackFrame {
        StackFrame {
            pc: 0,
            class,
            local: vec![Value::Uninitialized; max_locals as usize],
            op_stack: Vec::new(),
            max_stack,
            max_locals,
            code,
            thread_object: 0,
            method_lock: MethodLock::None,
            native_roots: Vec::new(),
            pause: None,
            callback: None,
            method_name,
            descriptor,
            class_name,
            instruction_pc: 0,
            throwable_id: 0,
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
    pub(crate) fn arguments(&self, method: &MethodInfo) -> Result<&[Value], Throwable> {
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
        for (param, value) in method.param.iter().zip(&args[receiver..]) {
            let valid = match param {
                DataType::Long => matches!(value, Value::Long(_)),
                DataType::Double => matches!(value, Value::Double(_)),
                DataType::Float => matches!(value, Value::Float(_)),
                DataType::Reference(_) | DataType::Array { .. } => {
                    matches!(value, Value::Reference(_) | Value::Null)
                }
                DataType::Unknown => false,
                _ => value.int_value().is_some(),
            };
            if !valid {
                return Err(self.verify_error("Invalid invocation argument type"));
            }
        }
        Ok(args)
    }
}

const MAX_STACK_FRAMES: usize = 1024;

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
    let mut callee =
        create_stack_frame(method).ok_or_else(|| caller.verify_error("Missing method code"))?;
    callee.thread_object = caller.thread_object;

    let args = caller.arguments(method)?;
    let mut slot = 0;
    for &value in args {
        slot = callee.store_local(slot, value)?;
    }
    caller.op_stack.truncate(caller.op_stack.len() - args.len());
    stack.push(callee);
    Ok(())
}

pub fn create_stack_frame(method_info: &MethodInfo) -> Option<StackFrame> {
    for attr in &method_info.attributes {
        match attr {
            AttributeInfo::Code(code_attr) => {
                let mut frame = StackFrame::new(
                    method_info.class_id as usize,
                    code_attr.max_stack,
                    code_attr.max_locals,
                    code_attr.code.clone(),
                    method_info.method_name.clone(),
                    method_info.descriptor.clone(),
                    method_info.class_name.clone(),
                );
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
