//! 链接时验证整个类。先找指令边界，再沿控制流模拟类型，不执行 Java 代码。
mod frame;
mod hierarchy;
mod instructions;
mod stack_map;

use super::class_loader::{read_type, utf8};
use crate::{
    classfile::{
        bytecode,
        class::{AttributeInfo, Class, CodeAttribute, ConstantPoolInfo as Cp, MethodAccessFlag},
    },
    common::error::{JvmError, Throwable},
    runtime::metaspace::Metaspace,
};
use frame::{Frame, Type};
use hierarchy::Hierarchy;
use std::collections::{HashMap, VecDeque};
use Type::*;

type Check<T> = Result<T, &'static str>;
const OBJECT: &str = "java/lang/Object";
const THROWABLE: &str = "java/lang/Throwable";

fn field_type(desc: &str) -> Check<(Type, &str)> {
    let (_, rest) = read_type(desc).ok_or("Invalid type descriptor")?;
    let token = &desc[..desc.len() - rest.len()];
    let value = match token.as_bytes()[0] {
        b'J' => Long,
        b'F' => Float,
        b'D' => Double,
        b'L' => Type::reference(&token[1..token.len() - 1]),
        b'[' => Type::reference(token),
        _ => Int,
    };
    Ok((value, rest))
}

fn signature(desc: &str) -> Check<(Vec<Type>, Option<Type>)> {
    let mut rest = desc.strip_prefix('(').ok_or("Invalid method descriptor")?;
    let mut args = Vec::new();
    while !rest.starts_with(')') {
        let (ty, next) = field_type(rest)?;
        args.push(ty);
        rest = next;
    }
    let ret = match &rest[1..] {
        "V" => None,
        s => match field_type(s)? {
            (ty, "") => Some(ty),
            _ => return Err("Invalid return descriptor"),
        },
    };
    Ok((args, ret))
}

pub(super) fn verify(class: &mut Class, space: &Metaspace) -> Result<(), Throwable> {
    let types = Hierarchy::new(class, space);
    for method in &class.method_info {
        let name = utf8(&class.constant_pool, method.name_index, &class.class_name)?;
        let desc = utf8(
            &class.constant_pool,
            method.descriptor_index,
            &class.class_name,
        )?;
        for attr in &method.attributes {
            let AttributeInfo::Code(code) = attr else {
                continue;
            };
            let (mut locals, result) = signature(desc).map_err(|_| {
                JvmError::class_format(&class.class_name, "Invalid method descriptor", None)
            })?;
            let constructor = name == "<init>" && class.class_name != OBJECT;
            if !MethodAccessFlag::Static.is_set(method.access_flag) {
                locals.insert(
                    0,
                    if constructor {
                        This
                    } else {
                        Type::reference(&class.class_name)
                    },
                );
            }
            let check = Method {
                types: &types,
                code,
                name,
                desc,
                result,
                constructor,
            };
            if locals.iter().map(Type::width).sum::<usize>() > code.max_locals as usize {
                return Err(check.format("Not enough local slots for arguments").into());
            }
            check.verify(&locals)?;
        }
    }
    // 运行时和 JIT 只用已验证的字节码。
    for method in &mut class.method_info {
        for attr in &mut method.attributes {
            if let AttributeInfo::Code(code) = attr {
                code.stack_map = None;
            }
        }
    }
    Ok(())
}

struct Method<'a> {
    types: &'a Hierarchy<'a>,
    code: &'a CodeAttribute,
    name: &'a str,
    desc: &'a str,
    result: Option<Type>,
    constructor: bool,
}

impl Method<'_> {
    fn format(&self, reason: &str) -> JvmError {
        JvmError::class_format(&self.types.class.class_name, reason, None)
    }

    fn error(&self, pc: usize, reason: &str) -> JvmError {
        JvmError::VerifyError {
            class_name: self.types.class.class_name.clone(),
            bytecode_offset: pc as u32,
            verification_error: reason.to_owned(),
            message: format!("Invalid bytecode in {}{}", self.name, self.desc),
        }
    }

    fn class_name(&self, index: u16) -> Check<&str> {
        let name = self
            .types
            .class
            .class_name_at(index)
            .ok_or("Expected class constant")?;
        if name.is_empty() || (name.starts_with('[') && !matches!(read_type(name), Some((_, "")))) {
            return Err("Invalid class constant");
        }
        Ok(name)
    }

    fn verify(&self, initial: &[Type]) -> Result<(), JvmError> {
        let code = &self.code.body.code;
        if code.is_empty() {
            return Err(self.format("Empty method body"));
        }
        let mut starts = vec![false; code.len()];
        let mut labels = vec![false; code.len()];
        let mut pc = 0;
        let mut ops = Vec::new();
        while pc < code.len() {
            let start = pc;
            starts[pc] = true;
            let op = bytecode::next(code, &mut pc)
                .ok_or_else(|| self.error(start, "Invalid or truncated instruction"))?;
            for dest in op.dest.into_iter().chain(op.cases.iter().map(|p| p.1)) {
                *labels
                    .get_mut(dest)
                    .ok_or_else(|| self.error(start, "Branch outside method"))? = true;
            }
            ops.push(op);
        }
        let mut handlers = Vec::new();
        for entry in &self.code.exception_table {
            let (start, end, dest) = (
                entry.start_pc as usize,
                entry.end_pc as usize,
                entry.handler_pc as usize,
            );
            if !starts[start] || (end != code.len() && !starts[end]) || !starts[dest] {
                return Err(self.format("Invalid exception table boundary"));
            }
            labels[dest] = true;
            let name = if entry.catch_type == 0 {
                THROWABLE
            } else {
                self.class_name(entry.catch_type)
                    .map_err(|s| self.format(s))?
            };
            if !self.types.assignable(name, THROWABLE) || self.code.max_stack == 0 {
                return Err(self.error(dest, "Invalid exception handler"));
            }
            handlers.push((start..end, dest, Type::reference(name)));
        }
        let mut edges = Edges::new(self, initial, &starts, labels[0])?;
        for (pc, &label) in labels.iter().enumerate() {
            if label && !starts[pc] {
                return Err(self.error(pc, "Branch into instruction operands"));
            }
            if label && edges.declared && !edges.frames.contains_key(&pc) {
                return Err(self.error(pc, "Missing stack map at branch target"));
            }
        }
        if edges.declared {
            for pair in ops.windows(2) {
                if terminal(pair[0].op) && !edges.frames.contains_key(&pair[1].pc) {
                    return Err(self.error(pair[1].pc, "Missing stack map after control transfer"));
                }
            }
        }
        for &entry in edges.frames.keys() {
            labels[entry] = true;
        }
        // 每个基本块只从自己的入口开始。分支和顺序执行都必须符合该入口的帧。
        while let Some(start) = edges.queue.pop_front() {
            let mut frame = edges.frames[&start].clone();
            let mut i = ops.partition_point(|op| op.pc < start);
            loop {
                let op = ops
                    .get(i)
                    .ok_or_else(|| self.error(code.len(), "Control falls off end of method"))?;
                let pc = op.pc;
                if pc != start && labels[pc] {
                    edges
                        .enter(pc, &frame, self.types)
                        .map_err(|s| self.error(pc, s))?;
                    break;
                }
                let mut check_handlers = |state: &Frame| -> Result<(), JvmError> {
                    for (range, dest, catch) in &handlers {
                        if range.contains(&pc) {
                            edges
                                .handler(*dest, state, catch, self.types)
                                .map_err(|s| self.error(pc, s))?;
                        }
                    }
                    Ok(())
                };
                check_handlers(&frame)?;
                self.step(op, &mut frame).map_err(|s| self.error(pc, s))?;
                // 构造失败后，不能用局部变量中的别名再次调用构造方法。
                // 处理器的入口必须同时兼容 invokespecial 前后的局部变量类型。
                if op.op == 0xb7 {
                    check_handlers(&frame)?;
                }
                if frame.depth > self.code.max_stack as usize {
                    return Err(self.error(pc, "Operand stack exceeds max_stack"));
                }
                for dest in op.dest.into_iter().chain(op.cases.iter().map(|p| p.1)) {
                    edges
                        .enter(dest, &frame, self.types)
                        .map_err(|s| self.error(pc, s))?;
                }
                if terminal(op.op) {
                    break;
                }
                i += 1;
            }
        }
        Ok(())
    }
}

fn terminal(op: u8) -> bool {
    matches!(op, 0xa7 | 0xaa..=0xb1 | 0xbf | 0xc8)
}

struct Edges {
    declared: bool,
    frames: HashMap<usize, Frame>,
    queue: VecDeque<usize>,
}

impl Edges {
    fn new(
        method: &Method,
        initial: &[Type],
        starts: &[bool],
        branch_to_entry: bool,
    ) -> Result<Self, JvmError> {
        let version = method.types.class.major_version;
        let declared = version >= 51 || (version == 50 && method.code.stack_map.is_some());
        let mut frames = if declared {
            stack_map::read(method, initial, starts)?
        } else {
            HashMap::new()
        };
        let entry = Frame::new(initial);
        if let Some(target) = frames.get(&0) {
            entry
                .check_target(target, method.types)
                .map_err(|s| method.error(0, s))?;
        } else {
            if declared && branch_to_entry {
                return Err(method.error(0, "Missing stack map at backward branch to entry"));
            }
            frames.insert(0, entry);
        }
        let mut queue: Vec<_> = frames.keys().copied().collect();
        queue.sort_unstable();
        Ok(Self {
            declared,
            frames,
            queue: queue.into(),
        })
    }

    fn enter(&mut self, pc: usize, incoming: &Frame, types: &Hierarchy) -> Check<()> {
        if self.declared || pc == 0 {
            return incoming.check_target(self.frames.get(&pc).ok_or("Missing stack map")?, types);
        }
        if let Some(target) = self.frames.get_mut(&pc) {
            if !target.merge(incoming, types)? {
                return Ok(());
            }
        } else {
            self.frames.insert(pc, incoming.clone());
        }
        self.queue.push_back(pc);
        Ok(())
    }

    fn handler(&mut self, pc: usize, before: &Frame, catch: &Type, types: &Hierarchy) -> Check<()> {
        // 异常路径保留当前局部变量，清空栈，再压入一个异常对象。
        if self.declared {
            let target = &self.frames[&pc];
            if target.stack.len() != 1 || !catch.fits(&target.stack[0], types) {
                return Err("Bad exception handler stack");
            }
            return before.check_locals(target, types);
        }
        let mut f = Frame {
            locals: before.locals.clone(),
            pending_this: before.pending_this,
            ..Frame::default()
        };
        f.push(catch.clone());
        self.enter(pc, &f, types)
    }
}
