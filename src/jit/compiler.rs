//! JVM 栈值在编译时变成 SSA 寄存器。分支把当前局部变量和栈值传给目标块，
//! 交给机器码后端之前完成 Java 类型检查、内联、循环优化和恢复点记录。
mod abi;
mod body;
mod branch;
mod constant;
mod continuation;
mod exit;
mod fill;
mod frame;
mod heap;
mod inline;
mod intrinsics;
mod invoke;
mod liveness;
mod local;
mod math;
mod recursion;
mod resolve;
mod tlab;
mod translate;
use crate::classloader::loader::Loader;
use body::*;
use branch::*;
use constant::constant;
pub(super) use constant::{component, literal};
use frame::*;
use inline::*;
use invoke::*;
use local::*;
use math::*;
use resolve::*;
use translate::*;

use super::{
    arm64,
    ir::{Type::*, *},
};
use super::{
    decode::{decode, Instruction},
    runtime::{CallTarget, Field, TypeCheck},
    slots::{Kind, SLOTS},
    CompileError, Compiled, Dependency, Exit, Operation, ResumeKind, SavedFrame,
};
use crate::{
    classfile::class::{
        AttributeInfo, Class, ConstantPoolInfo as Cp, ExceptionTable, InvocationKind,
        MethodAccessFlag, MethodIndex, ParameterLayout,
    },
    common::stack_frame::StackFrame,
    runtime::heap::Heap,
};
use std::{collections::HashMap, sync::Arc};
use Kind::*;

struct Output<'a> {
    concurrent_gc: bool,
    // 只有整个方法没有返回路径或循环没有回跳时，才使用这条依赖安排重试。
    waiting: Vec<Dependency>,
    typed: bool,
    optimized: bool,
    classes: &'a crate::runtime::classes::Classes,
    optimize_loop: bool,
    guards: guards::Guards,
    loops: loops::Loops,
    scalars: scalars::Scalars,
    last_field: Option<heap::FieldCheck>,
    last_cast: Option<(Block, Receiver)>,
    last_array: Option<heap::ArrayCheck>,
    loop_arrays: HashMap<Value, heap::ArrayHeader>,
    known_types: HashMap<Value, String>,
    // 成功分配的数组，附带已登记的上一层数组类型（若有）。
    fresh_arrays: HashMap<Value, Option<u32>>,
    fresh: HashMap<Value, objects::Allocation>,

    recursive: Option<recursion::DirectCall>,
    slots: Value,
    heap: Value,
    table: Value,
    operations: Vec<Arc<Operation>>,
    parents: Vec<Parent>,
    remaining: usize,
    returns: continuation::Returns,
    exits: Vec<Exit>,
    labels: HashMap<usize, (Block, Registers)>,
}

impl Output<'_> {
    // 首次链接和类初始化仍由 invokedynamic 负责。热路径只分配新对象并写入本次捕获值。
    fn lambda(
        &mut self,
        f: &mut Function,
        r: &mut Registers,
        body: &Body,
        pc: usize,
    ) -> Option<bool> {
        let Some(&id) = self
            .classes
            .cache(body.class.id)
            .lambdas
            .get(&(body.method_id, pc))
        else {
            return Some(false);
        };
        let class = self.classes.get(id)?;
        let start = r.stack.len().checked_sub(class.field_info.len())?;
        for (i, (field, &value)) in class.field_info.values().zip(&r.stack[start..]).enumerate() {
            if Kind::descriptor(&field.descriptor)? != value.0 {
                return None;
            }
            let v = bits(f, value);
            f.store(v, self.slots, (i * 8) as i32);
        }
        let zero = f.iconst(I32, 0);
        self.access(f, r, pc, Operation::Lambda(id), zero);
        r.stack.truncate(start);
        r.stack.push(read(f, self.slots, 0, Ref));
        Some(true)
    }

    fn known_receiver(&self, id: Value) -> Option<Receiver> {
        self.parents
            .iter()
            .rev()
            .filter_map(|p| p.receiver)
            .find(|this| this.id == id)
            .or_else(|| {
                self.recursive
                    .as_ref()?
                    .receiver
                    .filter(|this| this.id == id)
            })
            .or_else(|| self.fresh.get(&id).map(|o| o.receiver))
    }

    // 只用已通过接收者检查的实际类。接口和未知类型仍走运行时检查。
    fn inherits(&self, actual: u32, target: usize) -> bool {
        let mut id = actual as usize;
        for _ in 0..self.classes.len() {
            let Some(class) = self.classes.get(id) else {
                break;
            };
            if id == target {
                return true;
            }
            if class.super_class_name.is_empty() {
                break;
            }
            id = class.super_class_id;
        }
        false
    }

    fn proven_type(&self, id: Value, desc: &str) -> bool {
        if desc == "Ljava/lang/Object;" || self.known_types.get(&id).is_some_and(|ty| ty == desc) {
            return true;
        }
        let Some(name) = desc.strip_prefix('L').and_then(|s| s.strip_suffix(';')) else {
            return false;
        };
        self.known_receiver(id).is_some_and(|this| {
            let class = &self.classes[this.class as usize];
            std::iter::successors(Some(class), |c| {
                (!c.super_class_name.is_empty()).then(|| &self.classes[c.super_class_id])
            })
            .any(|c| c.loader.namespace() == 0 && c.class_name == name)
        })
    }
}
// 有效堆偏移为无符号 32 位数。
const UNKNOWN_OFFSET: i64 = -1;

// 同一个 SSA 值才可复用调用点的类型检查。只传递堆内偏移，不缓存裸指针。
#[derive(Clone, Copy)]
struct Receiver {
    id: Value,
    class: u32,
    offset: Value,
    ptr: Option<Value>,
}

struct Parent {
    join: Block,
    receiver: Option<Receiver>,
    regs: Registers,
    pc: usize,
    next: usize,
    target: MethodIndex,
}

// 每个方法有独立的跳转目标。内联方法的所有返回点都跳到同一个续接块。
struct Body<'a> {
    method_id: u16,
    handlers: &'a [ExceptionTable],
    class: &'a Class,
    code: &'a [u8],
    max_stack: u16,
    start: usize,
    end: usize,
    osr: bool,
    constructor: bool,
    join: Option<(Block, &'a str)>,
}

struct Program<'a> {
    osr_live: Option<&'a [liveness::Live]>,
    compact: bool,
    optimized: bool,
    tiered: bool,
    handlers: &'a [ExceptionTable],
    classes: &'a crate::runtime::classes::Classes,
    heap: &'a Heap,
}

impl Program<'_> {
    fn decode_body(
        &self,
        code: &[u8],
        start: usize,
        end: usize,
        osr: bool,
    ) -> Option<(Vec<Instruction>, std::collections::BTreeSet<usize>)> {
        let body = super::decode::region(code, start, end, osr && self.osr_live.is_some())?;
        // invokedynamic 首次链接仍依赖分层模式的重入点。
        if !self.tiered && body.0.iter().any(|i| i.op == 0xba) {
            return None;
        }
        Some(body)
    }

    fn allocation(
        &self,
        caller: &Class,
        ins: &Instruction,
        waiting: &mut Vec<Dependency>,
    ) -> Option<Operation> {
        let index = ins.arg as u16;
        match ins.op {
            0xbb => {
                // 复用解释器做过访问检查和可实例化检查的结果。初始化失败或仍在进行时不可使用。
                let Some(&id) = self.classes.cache(caller.id).new_classes.get(&index) else {
                    waiting.push(Dependency::Allocation(caller.id, index));
                    return None;
                };
                if !self.classes.get(id)?.init.initialized() {
                    waiting.push(Dependency::Initialization(id));
                    return None;
                }
                Some(Operation::Object(id))
            }
            0xbc if (4..=11).contains(&index) => Some(Operation::BasicArray(index as u8)),
            0xbd => {
                let Some((class, rank, atype)) = component(self.classes, caller, index) else {
                    waiting.push(Dependency::Type(caller.id, index));
                    return None;
                };
                Some(Operation::ReferenceArray {
                    class,
                    rank: rank.checked_add(1)?,
                    atype,
                })
            }
            _ => None,
        }
    }
}

const COLD_CALL_LIMIT: usize = 32;
const NORMAL_BYTES: usize = 2048;

// 分层编译有独立的方法入口和调用后恢复点，大方法不再复制进调用者。
fn method_limit(tiered: bool) -> usize {
    if tiered {
        4096
    } else {
        NORMAL_BYTES
    }
}

struct InlineCall {
    limit: usize,
    receiver: Option<u32>,
    target: MethodIndex,
    alternate: Option<Block>,
    join: Block,
}

// 识别 javac 编译的 a >= b ? a : b 及其最小值形式。只匹配完整整数方法体，
// 不依赖类名，也不改变浮点数的 NaN 和带符号零规则。
struct Translation {
    kernels: Vec<Function>,
    optimized: super::stats::Optimizations,
    exits: Vec<Exit>,
    operations: Vec<Arc<Operation>>,
    continuations: Vec<super::continuation::Point>,
    eliminated: usize,
    unresolved: Option<Arc<[Dependency]>>,
}

#[derive(Clone, Copy)]
pub(super) struct Backend {
    tiered: bool,
    optimized: bool,
}

impl Backend {
    pub fn new(startup: bool, tiered: bool) -> Result<Self, String> {
        if !arm64::SUPPORTED {
            return Err("JIT requires ARM64 on macOS or Linux. Use -Xint on this platform".into());
        }
        Ok(Self {
            tiered,
            optimized: !startup,
        })
    }
}

// 后台线程只接收自有的 IR 和元数据，不借用 Java 栈帧。
pub(super) struct Prepared {
    body: Function,
    typed: bool,
    recursive: bool,
    lock_receiver: bool,
    input: Vec<Kind>,
    preserve_locals: bool,
    return_type: TypeCheck,
    translation: Translation,
}

pub(super) fn prepare(
    backend: Backend,
    frame: &StackFrame,
    classes: &crate::runtime::classes::Classes,
    heap: &Heap,
    end: usize,
    osr: bool,
) -> Result<Prepared, CompileError> {
    let size = end.checked_sub(frame.pc).ok_or("invalid-range")?;
    if size > method_limit(backend.tiered && !osr)
        || frame.local.len() + frame.max_stack as usize > SLOTS
    {
        return Err("size-limit".into());
    }
    if size > NORMAL_BYTES {
        return compile_method(backend, frame, classes, heap, end, osr, true);
    }
    let result = compile_method(backend, frame, classes, heap, end, osr, false);
    // 深层内联可能在到达第一个 return 前耗尽预算。只重试一次，改用独立的方法入口。
    if matches!(result, Err(CompileError::Unsupported("no-return"))) {
        return compile_method(backend, frame, classes, heap, end, osr, true);
    }
    result
}

fn compile_method(
    backend: Backend,
    frame: &StackFrame,
    classes: &crate::runtime::classes::Classes,
    heap: &Heap,
    end: usize,
    osr: bool,
    compact: bool,
) -> Result<Prepared, CompileError> {
    let method = classes
        .get(frame.class)
        .and_then(|class| class.method_info.get(frame.method_id as usize));
    let synchronized = method.is_some_and(|m| MethodAccessFlag::Synchronized.is_set(m.access_flag));
    // 静态同步方法需要创建或查找 Class 镜像，仍由解释器负责。
    if synchronized && method.is_some_and(|m| MethodAccessFlag::Static.is_set(m.access_flag)) {
        return Err("synchronized".into());
    }
    let lock_receiver = synchronized && !osr;
    let handlers = method
        .and_then(|method| {
            method.attributes.iter().find_map(|a| match a {
                AttributeInfo::Code(c) => Some(c.exception_table.as_slice()),
                _ => None,
            })
        })
        .unwrap_or_default();
    let mut input = frame
        .local
        .iter()
        .map(|&v| Kind::of(v))
        .collect::<Option<Vec<_>>>()
        .ok_or("local-type")?;
    let recursive = if handlers.is_empty() && !osr && frame.pc == 0 && frame.code.len() == end {
        recursion::DirectCall::detect(frame, classes, &input)
    } else {
        None
    };
    let self_call = recursive.is_some();
    let typed = self_call || (backend.tiered && !osr && !lock_receiver && input.len() <= 64);
    let mut f = Function::new();
    f.params.extend([I64; 3]);
    if typed {
        f.params.extend(
            input
                .iter()
                .filter(|&&k| !matches!(k, Empty | Tail))
                .map(|k| k.ty()),
        );
        if self_call {
            f.params.push(I32); // 剩余递归深度
        }
    }
    let osr_live = if osr {
        liveness::whole_method(&frame.code, frame.pc, end, handlers)
    } else {
        None
    };
    let translation = translate(
        &mut f,
        frame,
        &Program {
            osr_live: osr_live.as_deref(),
            compact,
            tiered: backend.tiered,
            optimized: backend.optimized,
            classes,
            heap,
            handlers,
        },
        recursive,
        (end, osr),
        typed,
        &mut input,
    )?;

    log::debug!(
        "{}.{}, pc {}..{}\n{}",
        frame.class_name,
        frame.method_name,
        frame.pc,
        end,
        f.display()
    );
    Ok(Prepared {
        body: f,
        typed,
        recursive: self_call,
        lock_receiver,
        input,
        preserve_locals: osr_live.is_none() && !handlers.is_empty(),
        return_type: TypeCheck::new(
            frame.descriptor.rsplit_once(')').map_or("", |(_, ret)| ret),
            classes[frame.class].loader,
        ),
        translation,
    })
}

impl Prepared {
    pub(super) fn finish(self) -> Result<Compiled, &'static str> {
        let Prepared {
            body,
            typed,
            recursive,
            lock_receiver,
            input,
            preserve_locals,
            return_type,
            translation:
                Translation {
                    kernels,
                    optimized,
                    exits,
                    operations,
                    continuations,
                    eliminated,
                    unresolved,
                },
        } = self;
        let adapter = typed.then(|| abi::adapter(&input, recursive));
        let (memory, entry, typed, size) =
            arm64::compile(&body, &kernels, adapter.as_ref(), recursive)?;
        Ok(Compiled {
            reported: false.into(),
            resumed: false.into(),
            continuations,
            _memory: memory,
            entry,
            typed,
            lock_receiver,
            _operations: operations,
            optimized,
            unresolved,
            eliminated,
            input,
            preserve_locals,
            return_type,
            exits,
            size,
            lease: None,
        })
    }
}

pub(super) fn compile(
    backend: Backend,
    frame: &StackFrame,
    classes: &crate::runtime::classes::Classes,
    heap: &Heap,
    end: usize,
    osr: bool,
) -> Result<Compiled, CompileError> {
    Ok(prepare(backend, frame, classes, heap, end, osr)?.finish()?)
}

mod optimizer;
use intrinsics::{atomic, concat, hashmap};
use optimizer::{guards, loops, objects, scalars};
