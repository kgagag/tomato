//! JVM 栈值在编译时变成 SSA 寄存器。分支把当前局部变量和栈值传给目标块，
//! Cranelift 负责合并来自不同路径的值、分配物理寄存器和生成机器码。
use crate::classloader::loader::Loader;
mod abi;
mod atomic;
mod concat;
mod continuation;
mod guards;
mod heap;
mod liveness;
mod loops;
mod objects;
mod recursion;
mod scalars;
mod tlab;
use super::{
    decode::{decode, Instruction},
    runtime::{CallTarget, Field, TypeCheck},
    slots::{Kind, SLOTS},
    CompileError, Compiled, Dependency, Entry, Exit, Operation, ResumeKind, SavedFrame,
};
use crate::{
    classfile::class::{
        AttributeInfo, Class, ConstantPoolInfo as Cp, ExceptionTable, InvocationKind,
        MethodAccessFlag, MethodIndex, ParameterLayout,
    },
    common::stack_frame::StackFrame,
    runtime::heap::Heap,
};
use cranelift_codegen::ir::{
    condcodes::{FloatCC, IntCC},
    types::*,
    AbiParam, Block, BlockArg, InstBuilder, MemFlagsData, Value,
};
use cranelift_codegen::isa::CallConv;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::Module;
use std::{collections::HashMap, sync::Arc};
use Kind::*;

#[derive(Clone, Copy)]
struct Reg(Kind, Value);

#[derive(Clone)]
struct Registers {
    locals: Vec<Reg>,
    stack: Vec<Reg>,
    fuel: Value,
}

impl Registers {
    fn pop(&mut self, kind: Kind) -> Option<Value> {
        let Reg(k, v) = self.stack.pop()?;
        (k == kind).then_some(v)
    }

    fn get(&self, i: usize, k: Kind) -> Option<Value> {
        let Reg(kind, v) = *self.locals.get(i)?;
        if k != kind || k.wide() && self.locals.get(i + 1)?.0 != Tail {
            return None;
        }
        Some(v)
    }

    fn set(&mut self, i: usize, r: Reg) -> Option<()> {
        if self.locals.get(i)?.0 == Tail && i > 0 {
            self.locals[i - 1].0 = Empty;
        }
        if self.locals[i].0.wide() {
            self.locals.get_mut(i + 1)?.0 = Empty;
        }
        self.locals[i] = r;
        if r.0.wide() {
            *self.locals.get_mut(i + 1)? = Reg(Tail, r.1);
        }
        Some(())
    }

    fn depth(&self) -> usize {
        self.stack.iter().map(|v| 1 + usize::from(v.0.wide())).sum()
    }

    fn all(&self) -> impl Iterator<Item = &Reg> {
        self.locals.iter().chain(&self.stack)
    }

    fn keep_live(&mut self, live: liveness::Live) {
        for (i, reg) in self.locals.iter_mut().enumerate() {
            if !live.contains(i) {
                reg.0 = Empty;
            }
        }
    }
}

// 把寄存器中的原始位写回临时槽，浮点数不能做数值转换。
fn bits(f: &mut FunctionBuilder, Reg(k, v): Reg) -> Value {
    match k {
        Float => {
            let x = f.ins().bitcast(I32, MemFlagsData::new(), v);
            f.ins().uextend(I64, x)
        }
        Double => f.ins().bitcast(I64, MemFlagsData::new(), v),
        Long => v,
        _ => f.ins().uextend(I64, v),
    }
}

fn read(f: &mut FunctionBuilder, ptr: Value, i: usize, k: Kind) -> Reg {
    let raw = f.ins().load(I64, MemFlagsData::new(), ptr, (i * 8) as i32);
    from_bits(f, raw, k)
}

fn from_bits(f: &mut FunctionBuilder, raw: Value, k: Kind) -> Reg {
    let v = if k.wide() {
        raw
    } else {
        f.ins().ireduce(I32, raw)
    };
    Reg(
        k,
        if matches!(k, Float | Double) {
            f.ins().bitcast(k.ty(), MemFlagsData::new(), v)
        } else {
            v
        },
    )
}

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
        f: &mut FunctionBuilder,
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
            f.ins()
                .store(MemFlagsData::new(), v, self.slots, (i * 8) as i32);
        }
        let zero = f.ins().iconst(I32, 0);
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

    fn edge(
        &mut self,
        f: &mut FunctionBuilder,
        pc: usize,
        r: &Registers,
        live: liveness::Live,
    ) -> Option<(Block, Vec<BlockArg>)> {
        let (block, params) = self.labels.entry(pc).or_insert_with(|| {
            let b = f.create_block();
            let mut params = r.clone();
            params.fuel = f.append_block_param(b, I32);
            params.keep_live(live);
            for Reg(k, v) in params.locals.iter_mut().chain(&mut params.stack) {
                if !matches!(k, Empty | Tail) {
                    *v = f.append_block_param(b, k.ty());
                }
            }
            (b, params)
        });
        if params.stack.len() != r.stack.len() {
            return None;
        }
        let mut args = vec![BlockArg::Value(r.fuel)];
        for (i, (expect, actual)) in params.all().zip(r.all()).enumerate() {
            if i < params.locals.len() && !live.contains(i) {
                continue;
            }
            if expect.0 != actual.0 {
                return None;
            }
            if !matches!(expect.0, Empty | Tail) {
                args.push(BlockArg::Value(actual.1));
            }
        }
        Some((*block, args))
    }

    fn finish(&mut self, f: &mut FunctionBuilder, exit: Exit, value: Option<Value>) {
        let mut index = self.exits.len() as u32;
        if self.typed && self.optimized && matches!(exit, Exit::Return(..)) {
            index |= abi::RETURNED;
        }
        let id = f.ins().iconst(I32, i64::from(index));
        self.exits.push(exit);
        if self.typed {
            let bits =
                value.unwrap_or_else(|| f.ins().load(I64, MemFlagsData::new(), self.slots, 0));
            f.ins().return_(&[id, bits]);
        } else {
            if let Some(value) = value {
                f.ins().store(MemFlagsData::new(), value, self.slots, 0);
            }
            f.ins().return_(&[id]);
        }
    }

    fn spill(&mut self, f: &mut FunctionBuilder, r: &Registers, pc: usize, kind: ResumeKind) {
        if self.recursive.is_some() {
            self.stop_recursion(f);
        }
        let mut frames = Vec::with_capacity(self.parents.len() + 1);
        let mut slot = 0;
        // 从最外层调用者到当前帧。父帧已弹出参数，返回后从 invoke 的下一条继续。
        for (regs, pc, instruction_pc, callee) in self
            .parents
            .iter()
            .map(|p| (&p.regs, p.next, p.pc, Some(p.target)))
            .chain(std::iter::once((r, pc, pc, None)))
        {
            for &reg in regs.all() {
                if !matches!(reg.0, Empty | Tail) {
                    let v = bits(f, reg);
                    f.ins().store(MemFlagsData::new(), v, self.slots, slot * 8);
                }
                slot += 1;
            }
            frames.push(SavedFrame {
                pc,
                instruction_pc,
                callee,
                kinds: regs.all().map(|v| v.0).collect(),
            });
        }
        let remaining = f.ins().uextend(I64, r.fuel);
        f.ins().store(
            MemFlagsData::new(),
            remaining,
            self.slots,
            (SLOTS * 8) as i32,
        );
        self.finish(f, Exit::Resume(frames, kind), None);
    }

    // 失败时恢复指令执行前的栈，由原指令精确抛异常，之前的写操作不会重做。
    fn guard(&mut self, f: &mut FunctionBuilder, ok: Value, r: &Registers, pc: usize) {
        let fail = f.create_block();
        self.checked(f, ok, fail, r, pc);
    }

    // 机器码嵌入本版本的只读操作地址。Arc 的分配位置固定，生命周期覆盖编译、
    // 后台发布、运行和挂起恢复，调用时不需要切换解释器的操作表。
    fn operation(&mut self, f: &mut FunctionBuilder, op: Operation) -> Value {
        let op = Arc::new(op);
        let address = Arc::as_ptr(&op) as usize;
        self.operations.push(op);
        f.ins().iconst(I64, address as i64)
    }

    fn access(
        &mut self,
        f: &mut FunctionBuilder,
        r: &Registers,
        pc: usize,
        mut op: Operation,
        id: Value,
    ) {
        // 只有已知不会写入或发布对象的辅助操作可以沿用字段值。
        if !matches!(
            op,
            Operation::Descriptor(..)
                | Operation::ArrayDescriptor(..)
                | Operation::Cast(..)
                | Operation::InstanceOf(..)
                | Operation::Subclass(_)
                | Operation::GetClass
                | Operation::TypeQuery { .. }
                | Operation::ReadReference
                | Operation::Object(_)
                | Operation::BasicArray(_)
                | Operation::ReferenceArray { .. }
        ) {
            self.scalars.forget(f);
        }
        let mut cached = None;
        // 编译时解析数组描述符，执行时仍按解释器的规则检查实际类型和协变。
        if let Operation::Descriptor(check) | Operation::Cast(check) = &op {
            if check.loader.namespace() == 0 {
                let desc = &check.text;
                let descriptor = matches!(op, Operation::Descriptor(..));
                if descriptor && self.proven_type(id, desc) {
                    return;
                }
                if let Some((rank, atype, base)) =
                    crate::interpreter::instructions::opcode_array::array_type(desc)
                {
                    if rank == 1 && (base.is_none() || base == Some("java/lang/Object")) {
                        self.check_array_type(f, r, pc, id, atype);
                        return;
                    }
                    op = Operation::ArrayDescriptor(rank, atype, base.map(Into::into));
                }
                if descriptor {
                    cached = self.guards.descriptor(f, id, self.table);
                }
            }
        }
        let ptr = self.operation(f, op);
        let done = if self.optimized && cached.is_none() {
            match self.operations.last().unwrap().as_ref() {
                Operation::ArrayDescriptor(rank, 12, Some(name)) => {
                    self.exact_array(f, id, *rank, name)
                }
                Operation::Descriptor(check) if check.loader.namespace() == 0 => {
                    let last = std::ptr::from_ref(&check.last) as usize;
                    Some(self.type_guard(f, id, last))
                }
                _ => None,
            }
        } else {
            None
        };
        let ok = abi::helper(
            f,
            super::runtime::access as *const () as usize,
            &[
                (I64, self.heap),
                (I64, self.table),
                (I64, ptr),
                (I32, id),
                (I64, self.slots),
            ],
            I32,
        );
        self.guard(f, ok, r, pc);
        if let Some(block) = done {
            f.ins().jump(block, &[]);
            f.switch_to_block(block);
        }
        if let Some((site, version)) = cached {
            site.remember(f, id, version);
        }
    }
}

fn condition(f: &mut FunctionBuilder, r: &mut Registers, op: u8) -> Option<Value> {
    let k = if matches!(op, 0xa5 | 0xa6 | 0xc6 | 0xc7) {
        Ref
    } else {
        Int
    };
    let b = if (0x9f..=0xa6).contains(&op) {
        r.pop(k)?
    } else {
        f.ins().iconst(I32, 0)
    };
    let a = r.pop(k)?;
    let cc = match op {
        0x99 | 0x9f | 0xa5 | 0xc6 => IntCC::Equal,
        0x9a | 0xa0 | 0xa6 | 0xc7 => IntCC::NotEqual,
        0x9b | 0xa1 => IntCC::SignedLessThan,
        0x9c | 0xa2 => IntCC::SignedGreaterThanOrEqual,
        0x9d | 0xa3 => IntCC::SignedGreaterThan,
        0x9e | 0xa4 => IntCC::SignedLessThanOrEqual,
        _ => return None,
    };
    Some(f.ins().icmp(cc, a, b))
}

fn math(
    f: &mut FunctionBuilder,
    r: &mut Registers,
    ins: &Instruction,
    out: &mut Output,
) -> Option<()> {
    let op = ins.op;
    let k = if op >= 0x78 {
        if op.is_multiple_of(2) {
            Int
        } else {
            Long
        }
    } else {
        [Int, Long, Float, Double][(op % 4) as usize]
    };
    if (0x74..=0x77).contains(&op) {
        let v = r.pop(k)?;
        let neg = if matches!(k, Float | Double) {
            f.ins().fneg(v)
        } else {
            f.ins().ineg(v)
        };
        r.stack.push(Reg(k, neg));
        return Some(());
    }
    if matches!(op, 0x6c | 0x6d | 0x70 | 0x71) {
        let b = r.stack.last()?.0;
        if b != k {
            return None;
        }
        let rhs = r.stack.last()?.1;
        let nonzero = f.ins().icmp_imm(IntCC::NotEqual, rhs, 0);
        out.guard(f, nonzero, r, ins.pc);
    }
    let b = r.pop(if (0x78..=0x7d).contains(&op) { Int } else { k })?;
    let a = r.pop(k)?;
    let v = match op {
        0x60 | 0x61 => f.ins().iadd(a, b),
        0x62 | 0x63 => f.ins().fadd(a, b),
        0x64 | 0x65 => f.ins().isub(a, b),
        0x66 | 0x67 => f.ins().fsub(a, b),
        0x68 | 0x69 => f.ins().imul(a, b),
        0x6a | 0x6b => f.ins().fmul(a, b),
        0x6e | 0x6f => f.ins().fdiv(a, b),
        0x6c | 0x6d | 0x70 | 0x71 => {
            // MIN / -1 在 Java 中按补码溢出，不能让 CPU 陷入除法异常。
            let minus_one = f.ins().icmp_imm(IntCC::Equal, b, -1);
            let one = f.ins().iconst(k.ty(), 1);
            let divisor = f.ins().select(minus_one, one, b);
            if op >= 0x70 {
                f.ins().srem(a, divisor)
            } else {
                let neg = f.ins().ineg(a);
                let div = f.ins().sdiv(a, divisor);
                f.ins().select(minus_one, neg, div)
            }
        }
        0x78 | 0x79 => f.ins().ishl(a, b),
        0x7a | 0x7b => f.ins().sshr(a, b),
        0x7c | 0x7d => f.ins().ushr(a, b),
        0x7e | 0x7f => f.ins().band(a, b),
        0x80 | 0x81 => f.ins().bor(a, b),
        0x82 | 0x83 => f.ins().bxor(a, b),
        _ => return None,
    };
    r.stack.push(Reg(k, v));
    Some(())
}

fn convert(f: &mut FunctionBuilder, r: &mut Registers, op: u8) -> Option<()> {
    let (k, v) = match op {
        0x85 => (Long, f.ins().sextend(I64, r.pop(Int)?)),
        0x88 => (Int, f.ins().ireduce(I32, r.pop(Long)?)),
        0x86 | 0x89 => (
            Float,
            f.ins()
                .fcvt_from_sint(F32, r.pop(if op == 0x86 { Int } else { Long })?),
        ),
        0x87 | 0x8a => (
            Double,
            f.ins()
                .fcvt_from_sint(F64, r.pop(if op == 0x87 { Int } else { Long })?),
        ),
        0x8b | 0x8e => (
            Int,
            f.ins()
                .fcvt_to_sint_sat(I32, r.pop(if op == 0x8b { Float } else { Double })?),
        ),
        0x8c | 0x8f => (
            Long,
            f.ins()
                .fcvt_to_sint_sat(I64, r.pop(if op == 0x8c { Float } else { Double })?),
        ),
        0x8d => (Double, f.ins().fpromote(F64, r.pop(Float)?)),
        0x90 => (Float, f.ins().fdemote(F32, r.pop(Double)?)),
        0x91..=0x93 => {
            let x = f
                .ins()
                .ireduce(if op == 0x91 { I8 } else { I16 }, r.pop(Int)?);
            (
                Int,
                if op == 0x92 {
                    f.ins().uextend(I32, x)
                } else {
                    f.ins().sextend(I32, x)
                },
            )
        }
        0x94..=0x98 => {
            let k = match op {
                0x94 => Long,
                0x95 | 0x96 => Float,
                _ => Double,
            };
            let b = r.pop(k)?;
            let a = r.pop(k)?;
            let (eq, gt) = if k == Long {
                (
                    f.ins().icmp(IntCC::Equal, a, b),
                    f.ins().icmp(IntCC::SignedGreaterThan, a, b),
                )
            } else {
                let gt = if op == 0x96 || op == 0x98 {
                    FloatCC::UnorderedOrGreaterThan
                } else {
                    FloatCC::GreaterThan
                };
                (f.ins().fcmp(FloatCC::Equal, a, b), f.ins().fcmp(gt, a, b))
            };
            let zero = f.ins().iconst(I32, 0);
            let one = f.ins().iconst(I32, 1);
            let neg = f.ins().iconst(I32, -1);
            let sign = f.ins().select(gt, one, neg);
            (Int, f.ins().select(eq, zero, sign))
        }
        _ => return None,
    };
    r.stack.push(Reg(k, v));
    Some(())
}

// 仅查询已经加载且可访问的类型。数组的访问权限取决于最内层元素。
pub(super) fn component(
    classes: &crate::runtime::classes::Classes,
    caller: &Class,
    index: u16,
) -> Option<(u32, u8, u8)> {
    let name = caller.class_name_at(index)?;
    let (rank, atype, element) = if name.starts_with('[') {
        crate::interpreter::instructions::opcode_array::array_type(name)?
    } else {
        (0, 12, Some(name.as_str()))
    };
    let id = if let Some(element) = element {
        let class = if matches!(caller.loader, Loader::User(_)) {
            &classes[*classes.cache(caller.id).resolved_types.get(element)?]
        } else {
            classes
                .iter()
                .find(|c| c.loader.namespace() == 0 && c.class_name == element)?
        };
        crate::interpreter::instructions::access::check_class(caller, class).ok()?;
        class.id as u32
    } else {
        0
    };
    Some((id, rank, atype))
}

// 只嵌入 GC 保活的类镜像和字面量。查询依赖和真正编译使用同一套检查。
pub(super) fn literal(
    classes: &crate::runtime::classes::Classes,
    heap: &Heap,
    caller: &Class,
    index: u16,
) -> Option<u32> {
    match caller.constant_pool.get(index as usize)? {
        Cp::Class(_) => {
            let name = caller.class_name_at(index)?;
            let (id, _, atype) = component(classes, caller, index)?;
            let loader = if atype == 12 {
                classes[id as usize].loader
            } else {
                Loader::Bootstrap
            };
            heap.class_mirror(loader, name)
        }
        Cp::String(text) => {
            let Cp::Utf8(text) = caller.constant_pool.get(*text as usize)? else {
                return None;
            };
            let id = heap.get_constant_string_pool(&text.encode_utf16().collect::<Vec<_>>())?;
            heap.roots
                .world
                .literals
                .lock()
                .unwrap()
                .contains(&id)
                .then_some(id)
        }
        _ => None,
    }
}

fn constant(
    f: &mut FunctionBuilder,
    ins: &Instruction,
    caller: &Class,
    program: &Program,
) -> Option<Reg> {
    let pool = &caller.constant_pool;
    let heap = program.heap;
    let op = ins.op;
    let mut k = Int;
    let v = match op {
        0x01 => {
            k = Ref;
            f.ins().iconst(I32, 0)
        }
        0x02..=0x08 => f.ins().iconst(I32, op as i64 - 3),
        0x09 | 0x0a => {
            k = Long;
            f.ins().iconst(I64, (op - 9) as i64)
        }
        0x0b..=0x0d => {
            k = Float;
            f.ins().f32const((op - 11) as f32)
        }
        0x0e..=0x0f => {
            k = Double;
            f.ins().f64const((op - 14) as f64)
        }
        0x10 | 0x11 => f.ins().iconst(I32, ins.arg as i64),
        _ => match (op, pool.get(ins.arg as usize)?) {
            (0x12 | 0x13, Cp::Integer(x)) => f.ins().iconst(I32, *x as i64),
            (0x12 | 0x13, Cp::Class(_) | Cp::String(_)) => {
                let id = literal(program.classes, heap, caller, ins.arg as u16)?;
                k = Ref;
                f.ins().iconst(I32, id as i64)
            }
            (0x12 | 0x13, Cp::Float(x)) => {
                k = Float;
                f.ins().f32const(*x)
            }
            (0x14, Cp::Long(x)) => {
                k = Long;
                f.ins().iconst(I64, *x)
            }
            (0x14, Cp::Double(x)) => {
                k = Double;
                f.ins().f64const(*x)
            }
            _ => return None,
        },
    };
    Some(Reg(k, v))
}

const TYPES: [Kind; 5] = [Int, Long, Float, Double, Ref];

fn local_slot(ins: &Instruction) -> (Kind, usize) {
    let op = ins.op;
    let store = op >= 0x36;
    let n = (op - if store { 0x36 } else { 0x15 }) as usize;
    if n < 5 {
        (TYPES[n], ins.arg as usize)
    } else {
        (TYPES[(n - 5) / 4], (n - 5) % 4)
    }
}

// javac 常在循环前把迭代器存进局部变量。区分“从未写过”和“进入循环后没再写过”。
fn last_writes(code: &[Instruction], slots: usize) -> Option<Vec<Option<usize>>> {
    let mut last = vec![None; slots];
    for ins in code {
        if matches!(ins.op, 0x36..=0x4e) {
            let (kind, i) = local_slot(ins);
            for slot in i..=i + usize::from(kind.wide()) {
                *last.get_mut(slot)? = Some(ins.pc);
            }
        } else if ins.op == 0x84 {
            *last.get_mut((ins.arg as u32 >> 16) as usize)? = Some(ins.pc);
        }
    }
    Some(last)
}

fn local(r: &mut Registers, ins: &Instruction) -> Option<()> {
    let (k, i) = local_slot(ins);
    if ins.op >= 0x36 {
        let v = r.pop(k)?;
        r.set(i, Reg(k, v))?;
    } else {
        r.stack.push(Reg(k, r.get(i, k)?));
    }

    Some(())
}

// 有效堆偏移为无符号 32 位数。
const UNKNOWN_OFFSET: i64 = -1;

// 同一个 SSA 值才可复用调用点的类型检查。只传递堆内偏移，不缓存裸指针。
#[derive(Clone, Copy)]
struct Receiver {
    id: Value,
    class: u32,
    offset: Value,
}

struct Parent {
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
    // 数组没有普通接收者的类编号。Object.getClass 是 final，可直接使用已解析的声明。
    fn object_get_class(&self, caller: &Class, index: usize) -> bool {
        let Some(target) = self
            .classes
            .cache(caller.id)
            .parameter_layouts
            .get(index)
            .and_then(|layout| layout.declared)
        else {
            return false;
        };
        let method = &self.classes[target.class_id as usize].method_info[target.method_id as usize];
        method.class_name == "java/lang/Object"
            && method.method_name == "getClass"
            && method.descriptor == "()Ljava/lang/Class;"
            && MethodAccessFlag::Native.is_set(method.access_flag)
            && MethodAccessFlag::Final.is_set(method.access_flag)
            && !MethodAccessFlag::Synchronized.is_set(method.access_flag)
            && matches!(caller.constant_pool.get(index), Some(Cp::Methodref(owner, _))
                if caller.class_name_at(*owner).is_some_and(|name| name == "java/lang/Object"))
    }

    fn decode_body(
        &self,
        code: &[u8],
        start: usize,
        end: usize,
    ) -> Option<(Vec<Instruction>, std::collections::BTreeSet<usize>)> {
        let body = decode(code, start, end)?;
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

fn local_method(class: &Class, index: usize) -> Option<&crate::classfile::class::MethodInfo> {
    let pool = &class.constant_pool;
    let Cp::Methodref(owner, sig) = pool.get(index)? else {
        return None;
    };
    if class.is_interface() || class.class_name_at(*owner)? != &class.class_name {
        return None;
    }
    let Cp::NameAndType(name, desc) = pool.get(*sig as usize)? else {
        return None;
    };
    let (Cp::Utf8(name), Cp::Utf8(desc)) = (pool.get(*name as usize)?, pool.get(*desc as usize)?)
    else {
        return None;
    };
    class
        .method_info
        .iter()
        .find(|m| &m.method_name == name && &m.descriptor == desc)
}

// 未执行过的 invokevirtual 也可能调用本类声明的方法。只在编译时使用这个候选，
// 不写回解释器缓存。receiver 仍逐次检查实际类型，传入子类时交回解释器分派。
fn local_virtual(class: &Class, index: usize) -> Option<ParameterLayout> {
    let method = local_method(class, index)?;
    let name = &method.method_name;
    let desc = &method.descriptor;
    if name.starts_with('<')
        || [
            MethodAccessFlag::Static,
            MethodAccessFlag::Private,
            MethodAccessFlag::Abstract,
            MethodAccessFlag::Native,
        ]
        .iter()
        .any(|flag| flag.is_set(method.access_flag))
    {
        return None;
    }
    let mut layout = crate::interpreter::instructions::opcode_invoke::parameter_layout(desc)?;
    let target = MethodIndex {
        class_id: class.id as u32,
        method_id: method.method_id,
    };
    layout.last_call = Some((InvocationKind::Virtual, target.class_id, target));
    Some(layout)
}

const COLD_CALL_LIMIT: usize = 32;

enum Inline {
    Unavailable,
    Continue,
    Exited,
}
fn inline(
    f: &mut FunctionBuilder,
    r: &mut Registers,
    out: &mut Output,
    program: &Program,
    body: &Body,
    ins: &Instruction,
) -> Option<Inline> {
    let index = ins.arg as usize;
    let op = ins.op;
    let pc = ins.pc;
    let cached = program
        .classes
        .cache(body.class.id)
        .parameter_layouts
        .get(index);
    let candidate = if cached.is_none() && op == 0xb6 {
        local_virtual(body.class, index)
    } else {
        None
    };
    let Some(layout) = cached.or(candidate.as_ref()) else {
        out.waiting
            .push(Dependency::Call(body.class.id, index as u16));
        return Some(Inline::Unavailable);
    };
    if op == 0xb6 && program.object_get_class(body.class, index) {
        let Reg(Ref, id) = *r.stack.last()? else {
            return None;
        };
        out.access(f, r, pc, Operation::GetClass, id);
        *r.stack.last_mut()? = read(f, out.slots, 0, Ref);
        return Some(Inline::Continue);
    }
    let feedback = program
        .classes
        .cache(body.class.id)
        .profiles
        .get(&(body.method_id, pc));
    let mut second = None;
    let (mut receiver, target) = if op == 0xb8 {
        let Some(target) = layout.static_target else {
            out.waiting
                .push(Dependency::Call(body.class.id, index as u16));
            return Some(Inline::Unavailable);
        };
        (None, target)
    } else {
        let Some((kind, class, target)) = feedback.and_then(|p| p.target(0)).or(layout.last_call)
        else {
            out.waiting
                .push(Dependency::Call(body.class.id, index as u16));
            return Some(Inline::Unavailable);
        };
        if !matches!(
            (op, kind),
            (0xb6, InvocationKind::Virtual)
                | (0xb7, InvocationKind::Special)
                | (0xb9, InvocationKind::Interface)
        ) {
            return Some(Inline::Unavailable);
        }
        if op == 0xb9 && body.code[pc + 3] as usize != layout.slots + 1 {
            return None;
        }
        if let Some((other_kind, other, method)) =
            feedback.map_or(layout.previous_call, |p| p.target(1))
        {
            if other_kind == kind && other != class {
                second = Some((other, method));
            }
        }
        (Some(class), target)
    };
    let class = program.classes.get(target.class_id as usize)?;
    let method = class.method_info.get(target.method_id as usize)?;
    if op == 0xb8 && !class.init.initialized() {
        out.waiting.push(Dependency::Initialization(class.id));
        return Some(Inline::Unavailable);
    }
    if method.method_name.starts_with('<') && !(op == 0xb7 && method.method_name == "<init>") {
        return Some(Inline::Unavailable);
    }
    // super(...) 的目标固定。外层已验证 this 属于当前类时，沿用它的实际类型。
    if body.constructor
        && method.method_name == "<init>"
        && body.class.super_class_id == class.id
        && !body.class.super_class_name.is_empty()
        && body.class.lambda_host.is_none()
    {
        let start = r.stack.len().checked_sub(layout.parameters.len() + 1)?;
        if let Some(this) = out.known_receiver(r.stack[start].1) {
            if out.inherits(this.class, body.class.id) {
                receiver = Some(this.class);
                second = None;
            }
        }
    }
    // 多态调用可能在 Java 和 native 之间切换。先按实际类型分派，再选择入口。
    let polymorphic =
        program.tiered && !out.optimize_loop && receiver.is_some() && second.is_some();
    if MethodAccessFlag::Native.is_set(method.access_flag) && !polymorphic {
        let Some(call) = crate::native::native::leaf_native(method) else {
            return Some(Inline::Unavailable);
        };
        if MethodAccessFlag::Static.is_set(method.access_flag) != receiver.is_none()
            || MethodAccessFlag::Synchronized.is_set(method.access_flag)
            || layout.parameters.len() != method.param.len()
        {
            return None;
        }
        let start = r.stack.len().checked_sub(layout.parameters.len())?;
        for (reg, range) in r.stack[start..].iter().zip(&layout.parameters) {
            if reg.0 != Kind::descriptor(method.descriptor.get(range.clone())?)? {
                return None;
            }
        }
        use crate::native::native::LeafNative;
        match call {
            LeafNative::IsInstance | LeafNative::IsAssignableFrom => {
                let receiver_slot = start.checked_sub(1)?;
                let [Reg(Ref, this), Reg(Ref, arg)] = r.stack[receiver_slot..] else {
                    return None;
                };
                out.receiver(f, r, pc, this, receiver?, None);
                let instance = matches!(call, LeafNative::IsInstance);
                if !instance {
                    out.access(
                        f,
                        r,
                        pc,
                        Operation::Descriptor(TypeCheck::new(
                            "Ljava/lang/Class;",
                            Loader::Bootstrap,
                        )),
                        arg,
                    );
                }
                let value = f.ins().uextend(I64, arg);
                f.ins().store(MemFlagsData::new(), value, out.slots, 0);
                out.access(f, r, pc, Operation::TypeQuery { instance }, this);
                r.stack.truncate(receiver_slot);
                r.stack.push(read(f, out.slots, 0, Int));
            }
            LeafNative::CurrentThread => {
                // 共享代码必须读取当前执行线程的对象。启动早期没有绑定时交给解释器。
                let thread = f.ins().load(
                    I32,
                    MemFlagsData::new(),
                    out.table,
                    std::mem::offset_of!(super::Runtime, thread_object) as i32,
                );
                let bound = f.ins().icmp_imm(IntCC::NotEqual, thread, 0);
                out.guard(f, bound, r, pc);
                r.stack.push(Reg(Ref, thread));
            }
            LeafNative::IdentityHash => {
                let Reg(Ref, id) = *r.stack.last()? else {
                    return None;
                };
                // 与解释器共享按需创建、随对象搬迁的身份哈希。
                if let Some(class) = receiver {
                    out.receiver(f, r, pc, id, class, None);
                }
                let hash = abi::helper(
                    f,
                    crate::jit::runtime::identity_hash as *const () as usize,
                    &[(I64, out.heap), (I32, id)],
                    I32,
                );
                *r.stack.last_mut()? = Reg(Int, hash);
            }
            LeafNative::ReadReference => {
                let receiver_slot = start.checked_sub(1)?;
                let [Reg(Ref, this), Reg(Ref, array), Reg(Long, offset)] = r.stack[receiver_slot..]
                else {
                    return None;
                };
                if out.optimize_loop {
                    out.guards.stable.insert(this);
                }
                out.receiver(f, r, pc, this, receiver?, None);
                let v = out.read_reference(f, r, pc, array, offset);
                r.stack.truncate(receiver_slot);
                r.stack.push(Reg(Ref, v));
            }
            LeafNative::AtomicWrite => {
                let receiver_slot = start.checked_sub(1)?;
                let [Reg(Ref, this), Reg(Ref, object), Reg(Long, offset), values @ ..] =
                    &r.stack[receiver_slot..]
                else {
                    return None;
                };
                let op = atomic::Write::new(*object, *offset, values, &method.method_name)?;
                if out.optimize_loop {
                    out.guards.stable.insert(*this);
                }
                out.receiver(f, r, pc, *this, receiver?, None);
                let result = out.atomic_write(f, r, pc, op);
                r.stack.truncate(receiver_slot);
                if let Some(v) = result {
                    r.stack.push(Reg(Int, v));
                }
            }
            LeafNative::BitCast(_) => {
                let k = Kind::descriptor(method.descriptor.rsplit_once(')')?.1)?;
                let [reg] = &mut r.stack[start..] else {
                    return None;
                };
                *reg = Reg(k, f.ins().bitcast(k.ty(), MemFlagsData::new(), reg.1));
            }
            LeafNative::ArrayCopy => {
                let [Reg(Ref, src), Reg(Int, from), Reg(Ref, dst), Reg(Int, to), Reg(Int, len)] =
                    r.stack[start..]
                else {
                    return None;
                };
                out.scalars.forget(f);
                let ok = abi::helper(
                    f,
                    super::runtime::array_copy as *const () as usize,
                    &[
                        (I64, out.heap),
                        (I32, src),
                        (I32, from),
                        (I32, dst),
                        (I32, to),
                        (I32, len),
                    ],
                    I32,
                );
                out.guard(f, ok, r, pc);
                r.stack.truncate(start);
            }
        }
        return Some(Inline::Continue);
    }
    let is_instance = usize::from(receiver.is_some());
    let start = r
        .stack
        .len()
        .checked_sub(method.param.len() + is_instance)?;
    // 同一个调用点的所有实现共用参数布局，引用检查只生成一次。
    if is_instance + layout.slots > SLOTS || method.param.len() != layout.parameters.len() {
        return None;
    }
    let mut args = Registers {
        locals: vec![Reg(Empty, r.fuel); is_instance + layout.slots],
        stack: vec![],
        fuel: r.fuel,
    };
    if receiver.is_some() {
        let this = r.stack[start];
        if this.0 != Ref {
            return None;
        }
        args.set(0, this)?;
    }
    let mut slot = is_instance;
    for (&arg, range) in r.stack[start + is_instance..]
        .iter()
        .zip(&layout.parameters)
    {
        let desc = method.descriptor.get(range.clone())?;
        if Kind::descriptor(desc)? != arg.0 {
            return None;
        }
        if arg.0 == Ref {
            out.access(
                f,
                r,
                pc,
                Operation::Descriptor(TypeCheck::new(desc, class.loader)),
                arg.1,
            );
        }
        args.set(slot, arg)?;
        slot += 1 + usize::from(arg.0.wide());
    }
    let ret = method.descriptor.rsplit_once(')')?.1;
    let join = f.create_block();
    let fuel = f.append_block_param(join, I32);
    let value = if ret == "V" {
        None
    } else {
        let k = Kind::descriptor(ret)?;
        Some(Reg(k, f.append_block_param(join, k.ty())))
    };
    if polymorphic {
        let kind = match op {
            0xb6 => InvocationKind::Virtual,
            0xb7 => InvocationKind::Special,
            0xb9 => InvocationKind::Interface,
            _ => return None,
        };
        let dynamic = CallTarget::Dispatch {
            caller: body.class.id,
            index,
            kind,
        };
        linked_call(f, out, r, pc, &args, dynamic, (join, ret))?;
        f.switch_to_block(join);
        r.stack.truncate(start);
        r.fuel = fuel;
        r.stack.extend(value);
        return Some(Inline::Continue);
    }
    // 两个已解析的接收者共享返回块。第一种类型不匹配时才检查第二种。
    let alternate = second.map(|_| f.create_block());
    // 冷分支可能只猜到了父类方法。第一次失配由解释器解析，以后查实际类型的分派缓存。
    let dispatch = (matches!(op, 0xb6 | 0xb9)
        && !out.known_receiver(r.stack[start].1).is_some_and(|this| {
            receiver == Some(this.class) || second.is_some_and(|(id, _)| id == this.class)
        }))
    .then(|| f.create_block());
    // 只给入口附近的小包装方法放宽首选目标的限制，避免复制两份大方法。
    // 未执行过的虚调用只尝试短方法，避免为冷分支展开大量代码。
    let limit = if program.tiered && !out.optimize_loop && out.recursive.is_none() {
        // 一个入口只优化一个循环。包装方法已有循环后，后续调用沿用基础层的小方法预算。
        if program.optimized && out.loops.backedges.is_empty() {
            96
        } else {
            32
        }
    } else if candidate.is_some() {
        COLD_CALL_LIMIT
    } else if out.parents.len() <= 1 && body.code.len() <= 64 {
        384
    } else {
        192
    };
    let first = InlineCall {
        limit,
        receiver,
        target,
        alternate: alternate.or(dispatch),
        join,
    };
    let mut returns = match inline_java(f, r, out, program, &args, ins, first)? {
        Inline::Unavailable => return Some(Inline::Unavailable),
        Inline::Continue => true,
        Inline::Exited => false,
    };
    if let (Some(block), Some((class, target))) = (alternate, second) {
        f.switch_to_block(block);
        let other = InlineCall {
            limit: 192,
            receiver: Some(class),
            target,
            alternate: dispatch,
            join,
        };
        match inline_java(f, r, out, program, &args, ins, other)? {
            Inline::Unavailable => {
                if let Some(block) = dispatch {
                    f.ins().jump(block, &[]);
                } else {
                    out.spill(f, r, pc, ResumeKind::Unsupported)
                }
            }
            Inline::Continue => returns = true,
            Inline::Exited => {}
        }
    }
    if let Some(block) = dispatch {
        f.switch_to_block(block);
        if returns {
            let kind = if op == 0xb6 {
                InvocationKind::Virtual
            } else {
                InvocationKind::Interface
            };
            let dynamic = CallTarget::Dispatch {
                caller: body.class.id,
                index,
                kind,
            };
            linked_call(f, out, r, pc, &args, dynamic, (join, ret))?;
        } else {
            out.spill(f, r, pc, ResumeKind::Guard);
        }
    }
    if !returns {
        return Some(Inline::Exited);
    }
    f.switch_to_block(join);
    r.stack.truncate(start);
    r.fuel = fuel;
    // 所有能到达返回块的路径均已检查过返回类型。
    if let Some(Reg(Ref, id)) = value {
        out.known_types.insert(id, ret.into());
    }
    r.stack.extend(value);
    Some(Inline::Continue)
}

fn linked_call(
    f: &mut FunctionBuilder,
    out: &mut Output,
    r: &Registers,
    pc: usize,
    child: &Registers,
    target: CallTarget,
    (join, ret): (Block, &str),
) -> Option<()> {
    // 独立的机器码入口也可能修改对象，快速调用不经过下面的运行时分派。
    out.scalars.forget(f);
    if out.optimized {
        if let CallTarget::Fixed(method) = target {
            out.typed_call(f, r, pc, child, method, join)?;
        }
    }
    // 引用参数的类型检查也会使用临时槽，必须全部通过后再写入参数。
    for (i, &reg) in child.locals.iter().enumerate() {
        if !matches!(reg.0, Empty | Tail) {
            let value = bits(f, reg);
            f.ins()
                .store(MemFlagsData::new(), value, out.slots, (i * 8) as i32);
        }
    }
    let zero = f.ins().iconst(I32, 0);
    let input = child.locals.iter().map(|v| v.0).collect();
    let result = if ret == "V" {
        None
    } else {
        Some(Kind::descriptor(ret)?)
    };
    out.access(f, r, pc, Operation::Call(target, input, result), zero);
    if let Some(kind) = result {
        let raw = read(f, out.slots, 0, kind);
        let value = narrow_return(f, raw.1, ret.as_bytes()[0]);
        f.ins()
            .jump(join, &[BlockArg::Value(r.fuel), BlockArg::Value(value)]);
    } else {
        f.ins().jump(join, &[BlockArg::Value(r.fuel)]);
    }
    Some(())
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
fn integer_extreme(
    f: &mut FunctionBuilder,
    args: &Registers,
    desc: &str,
    code: &[u8],
) -> Option<Value> {
    let (a, b, max) = match (desc, code) {
        // iload_0, iload_1, if_icmplt/gt, iload_0, goto, iload_1, ireturn
        ("(II)I", [0x1a, 0x1b, op @ (0xa1 | 0xa3), 0, 7, 0x1a, 0xa7, 0, 4, 0x1b, 0xac]) => {
            (args.get(0, Int)?, args.get(1, Int)?, *op == 0xa1)
        }
        // lload_0, lload_2, lcmp, iflt/gt, lload_0, goto, lload_2, lreturn
        ("(JJ)J", [0x1e, 0x20, 0x94, op @ (0x9b | 0x9d), 0, 7, 0x1e, 0xa7, 0, 4, 0x20, 0xad]) => {
            (args.get(0, Long)?, args.get(2, Long)?, *op == 0x9b)
        }
        _ => return None,
    };
    Some(if max {
        f.ins().smax(a, b)
    } else {
        f.ins().smin(a, b)
    })
}

fn inline_java(
    f: &mut FunctionBuilder,
    r: &Registers,
    out: &mut Output,
    program: &Program,
    args: &Registers,
    ins: &Instruction,
    call: InlineCall,
) -> Option<Inline> {
    let InlineCall {
        limit,
        receiver,
        target,
        alternate,
        join,
    } = call;
    let (pc, op) = (ins.pc, ins.op);
    let class = program.classes.get(target.class_id as usize)?;
    let method = class.method_info.get(target.method_id as usize)?;
    // 分别判断每个内联分支的实际类型，需要登记的对象在 invokespecial 处恢复。
    if method.is_object_init() && program.classes.get(receiver? as usize)?.has_finalizer {
        return Some(Inline::Unavailable);
    }
    let synchronized = MethodAccessFlag::Synchronized.is_set(method.access_flag);
    if (synchronized && receiver.is_none())
        || MethodAccessFlag::Static.is_set(method.access_flag) != receiver.is_none()
        || (!program.tiered && out.parents.iter().any(|p| p.target == target))
    {
        return Some(Inline::Unavailable);
    }
    let Some(code) = method.attributes.iter().find_map(|attr| match attr {
        AttributeInfo::Code(c) => Some(c),
        _ => None,
    }) else {
        return Some(Inline::Unavailable);
    };
    let bytes = &code.body.code;
    // 内联到上限时，和大方法一样尝试调用独立的机器码入口。
    // 同步方法保留独立入口，回退时才能把持有的监视器交给对应的 Java 帧。
    let link = synchronized
        || out.parents.len() >= super::MAX_INLINE_DEPTH
        || bytes.len() > limit
        || out.parents.iter().any(|p| p.target == target)
        || (program.tiered
            && !out.optimize_loop
            && class.class_name == "java/lang/String"
            && !method.method_name.starts_with('<'))
        || bytes.len() > out.remaining
        || (program.compact
            && bytes.len() > 8
            && limit != COLD_CALL_LIMIT
            && !method.method_name.starts_with('<'));
    let ret = method.descriptor.rsplit_once(')')?.1;
    if bytes.len() > 2048
        || (link
            && !program.tiered
            && (limit == COLD_CALL_LIMIT || method.method_name.starts_with('<')))
        || (!link && program.decode_body(bytes, 0, bytes.len()).is_none())
    {
        return Some(Inline::Unavailable);
    }
    let is_instance = usize::from(receiver.is_some());
    let start = r
        .stack
        .len()
        .checked_sub(method.param.len() + is_instance)?;
    let occupied: usize = out
        .parents
        .iter()
        .map(|p| p.regs.locals.len() + p.regs.stack.len())
        .sum();
    if occupied + r.locals.len() + start + code.max_locals as usize + code.max_stack as usize
        > SLOTS
    {
        return Some(Inline::Unavailable);
    }
    if args.locals.len() > code.max_locals as usize {
        return None;
    }
    if program.optimized
        && receiver.is_none()
        && code.exception_table.is_empty()
        && code.max_stack as usize >= args.locals.len()
    {
        if let Some(value) = integer_extreme(f, args, &method.descriptor, bytes) {
            f.ins().jump(join, &[r.fuel.into(), value.into()]);
            return Some(Inline::Continue);
        }
    }
    let checked = receiver.map(|class| out.receiver(f, r, pc, args.locals[0].1, class, alternate));
    if out.optimized
        && !out.concurrent_gc
        && !synchronized
        && op == 0xb6
        && receiver == Some(class.id as u32)
        && class.loader == Loader::Bootstrap
        && class.class_name == "java/lang/String"
        && method.method_name == "concat"
        && method.descriptor == "(Ljava/lang/String;)Ljava/lang/String;"
    {
        concat::string_call(f, out, r, pc, class, args, join);
    }
    if link {
        linked_call(f, out, r, pc, args, CallTarget::Fixed(target), (join, ret))?;
        return Some(Inline::Continue);
    }
    let mut child = args.clone();
    child
        .locals
        .resize(code.max_locals as usize, Reg(Empty, r.fuel));
    let mut parent = r.clone();
    parent.stack.truncate(start);
    out.parents.push(Parent {
        receiver: checked,
        regs: parent,
        pc,
        next: pc + if op == 0xb9 { 5 } else { 3 },
        target,
    });
    out.remaining -= bytes.len();
    let labels = std::mem::take(&mut out.labels);
    let callee = Body {
        method_id: target.method_id,
        handlers: &code.exception_table,
        class,
        code: bytes,
        max_stack: code.max_stack,
        start: 0,
        end: bytes.len(),
        osr: false,
        constructor: method.method_name == "<init>",
        join: Some((join, ret)),
    };
    // 内联方法的循环入口不一定经过，数组检查只在这个方法体内有效。
    let arrays = std::mem::take(&mut out.loop_arrays);
    let parent_loop = out.optimize_loop;
    let returns = emit_body(f, out, program, &callee, child)?;
    out.optimize_loop = parent_loop;
    out.loop_arrays = arrays;
    out.labels = labels;
    out.parents.pop();
    Some(if returns {
        Inline::Continue
    } else {
        Inline::Exited
    })
}

// 内联和直接递归都绕过了解释器的 ireturn，需要按 Java 返回类型收窄。
fn narrow_return(f: &mut FunctionBuilder, value: Value, ty: u8) -> Value {
    match ty {
        b'B' | b'S' | b'C' => {
            let v = f.ins().ireduce(if ty == b'B' { I8 } else { I16 }, value);
            if ty == b'C' {
                f.ins().uextend(I32, v)
            } else {
                f.ins().sextend(I32, v)
            }
        }
        b'Z' => f.ins().band_imm(value, 1),
        _ => value,
    }
}

fn inline_return(
    f: &mut FunctionBuilder,
    out: &mut Output,
    r: &Registers,
    ins: &Instruction,
    join: Block,
    ret: &str,
    loader: Loader,
) -> Option<()> {
    let mut args = vec![BlockArg::Value(r.fuel)];
    if ret == "V" {
        if ins.op != 0xb1 || !r.stack.is_empty() {
            return None;
        }
    } else {
        let k = Kind::descriptor(ret)?;
        let [Reg(actual, value)] = r.stack.as_slice() else {
            return None;
        };
        if *actual != k || TYPES.get((ins.op - 0xac) as usize)? != &k {
            return None;
        }
        if k == Ref {
            out.access(
                f,
                r,
                ins.pc,
                Operation::Descriptor(TypeCheck::new(ret, loader)),
                *value,
            );
        }
        let value = narrow_return(f, *value, ret.as_bytes()[0]);
        args.push(BlockArg::Value(value));
    }
    f.ins().jump(join, &args);
    Some(())
}

struct Translation {
    kernel: Option<loops::Kernel>,
    exits: Vec<Exit>,
    operations: Vec<Arc<Operation>>,
    continuations: Vec<super::continuation::Point>,
    eliminated: usize,
    unresolved: Option<Arc<[Dependency]>>,
}

fn translate(
    f: &mut FunctionBuilder,
    frame: &StackFrame,
    program: &Program,
    recursive: Option<recursion::DirectCall>,
    (end, osr): (usize, bool),
    module: &mut JITModule,
    input: &mut [Kind],
) -> Result<Translation, CompileError> {
    let class = program.classes.get(frame.class).ok_or("missing-class")?;
    let entry = f.create_block();
    f.append_block_params_for_function_params(entry);
    f.switch_to_block(entry);
    let start = f.create_block();
    let dispatch = f.create_block();
    f.ins().jump(dispatch, &[]);
    f.switch_to_block(start);
    let typed = f.func.signature.returns.len() == 2;
    let optimized = program.tiered && program.optimized;
    let mut out = Output {
        waiting: Vec::new(),
        typed,
        optimized,
        concurrent_gc: program.heap.concurrent().is_some(),
        classes: program.classes,
        optimize_loop: false,
        guards: Default::default(),
        loops: Default::default(),
        scalars: Default::default(),
        last_field: None,
        last_cast: None,
        last_array: None,
        loop_arrays: HashMap::new(),
        known_types: HashMap::new(),
        fresh_arrays: HashMap::new(),
        fresh: HashMap::new(),

        recursive,
        slots: f.block_params(entry)[0],
        heap: f.block_params(entry)[1],
        table: f.block_params(entry)[2],
        operations: vec![],
        parents: vec![],
        remaining: if optimized {
            512
        } else if program.tiered {
            160
        } else {
            1536
        },
        returns: Default::default(),
        exits: vec![],
        labels: HashMap::new(),
    };
    let mut parameter = 3;
    let r = Registers {
        locals: input
            .iter()
            .enumerate()
            .map(|(i, &k)| {
                if !typed {
                    return read(f, out.slots, i, k);
                }
                if matches!(k, Empty | Tail) {
                    return Reg(k, out.slots);
                }
                let v = f.block_params(entry)[parameter];
                parameter += 1;
                Reg(k, v)
            })
            .collect(),
        stack: vec![],
        fuel: f.ins().iconst(I32, super::LOOP_BUDGET),
    };
    let body = Body {
        method_id: frame.method_id,
        handlers: program.handlers,
        class,
        code: &frame.code,
        max_stack: frame.max_stack,
        start: frame.pc,
        end,
        osr,
        constructor: frame.method_name == "<init>",
        join: None,
    };
    if !emit_body(f, &mut out, program, &body, r).ok_or("translation")? {
        if !out.waiting.is_empty() {
            return Err(CompileError::Waiting(out.waiting.into()));
        }
        return Err(CompileError::Unsupported(if osr {
            "no-backedge"
        } else {
            "no-return"
        }));
    }
    // OSR 每次都从循环头进入，入口类型检查只需要覆盖循环头实际接收的值。
    if osr {
        let (_, header) = out.labels.get(&frame.pc).ok_or("no-backedge")?;
        for (kind, reg) in input.iter_mut().zip(&header.locals) {
            *kind = reg.0;
        }
    }
    f.switch_to_block(dispatch);
    out.guards.initialize(f);
    out.scalars.initialize(f);
    out.returns.dispatch(f, start, out.table);
    f.seal_all_blocks();
    let eliminated = if out.loops.has_volatile {
        0
    } else {
        objects::eliminate(f.func, &out.fresh, out.classes)
    };
    let kernel = if program.optimized {
        out.loops.optimize(f.func, &out.guards.versions, module)
    } else {
        None
    };
    Ok(Translation {
        kernel,
        exits: out.exits,
        operations: out.operations,
        continuations: out.returns.points,
        eliminated,
        unresolved: (out.optimized && !out.waiting.is_empty()).then(|| out.waiting.into()),
    })
}

fn backward(i: &Instruction) -> bool {
    i.dest.is_some_and(|x| x <= i.pc) || i.cases.iter().any(|&(_, x)| x <= i.pc)
}

fn emit_body(
    f: &mut FunctionBuilder,
    out: &mut Output,
    program: &Program,
    body: &Body,
    mut r: Registers,
) -> Option<bool> {
    let (class, osr, end) = (body.class, body.osr, body.end);
    let (instructions, labels) = program.decode_body(body.code, body.start, end)?;
    // 包装方法内联进来的循环沿用循环的调用策略，但不能重置整个方法的内联预算。
    let loop_start = instructions
        .iter()
        .flat_map(|i| {
            i.dest
                .into_iter()
                .chain(i.cases.iter().map(|c| c.1))
                .filter(|&dest| dest <= i.pc)
        })
        .min();
    let loop_body = program.optimized && (osr || loop_start.is_some());
    if loop_body {
        out.optimize_loop = true;
        if out.optimized && body.join.is_none() {
            out.remaining = 1536;
        }
    }
    if labels.len() > 128 {
        return None;
    }
    let local_live;
    let needed = if labels.is_empty() {
        &[][..]
    } else if let Some(live) = program.osr_live.filter(|_| osr) {
        live
    } else {
        local_live = liveness::analyze(body, &instructions)?;
        &local_live
    };
    // 从未被写入的引用参数，在循环头和分支汇合点仍是入口的同一个对象。
    let mut fixed = Vec::new();
    // 重新进入机器码时，方法入口的 SSA 值已不可用。
    let can_resume = program.tiered && body.join.is_none() && out.recursive.is_none();
    let restart =
        |i: &Instruction| osr && matches!(i.op, 0xa7 | 0xc8) && i.dest == Some(body.start);
    let call_resume = can_resume
        && instructions
            .iter()
            .any(|i| matches!(i.op, 0xb6..=0xba | 0xc2 | 0xc3));
    let has_resume = call_resume
        || (body.join.is_none() && instructions.iter().any(|i| backward(i) && !restart(i)));
    // 暂停恢复时，只有无条件回到同一循环头的回跳才能共用数组检查。
    let can_hoist = !has_resume
        || (!osr
            && !call_resume
            && out.recursive.is_none()
            && instructions
                .iter()
                .filter(|i| backward(i))
                .all(|i| matches!(i.op, 0xa7 | 0xc8) && i.dest == loop_start));
    let mut array_entry = None;
    let mut written = Vec::new();
    if !labels.is_empty() && (!has_resume || loop_body) {
        written = last_writes(&instructions, r.locals.len())?;
    }
    if !labels.is_empty() && !has_resume {
        fixed.extend(
            r.locals
                .iter()
                .copied()
                .enumerate()
                .filter(|(slot, reg)| reg.0 == Ref && written[*slot].is_none()),
        );
    }
    let mut live = true;
    let mut returns = false;
    let mut backedge = false;

    let mut skip = 0;
    for (pos, ins) in instructions.iter().enumerate() {
        if pos < skip {
            continue;
        }
        let pc = ins.pc;
        let op = ins.op;
        if labels.contains(&pc) {
            out.scalars.closed = true;
            if live
                && loop_body
                && can_hoist
                && labels.first() == Some(&pc)
                && out.labels.is_empty()
                && instructions[pos..].iter().any(|i| i.dest == Some(pc))
            {
                let mut code = &instructions[pos..];
                if has_resume {
                    // 循环结束后才访问的数组不需要恢复入口。
                    code = &code[..=code.iter().rposition(backward)?];
                }
                let lengths = r.loop_array_lengths(code, &written);
                if has_resume && lengths.iter().any(Option::is_some) {
                    array_entry = Some(out.loop_entry(f, &mut r, needed[pc - body.start])?);
                }
                out.hoist_arrays(f, &r, pc, lengths, &mut fixed);
            }
            if live {
                let (next, args) = out.edge(f, pc, &r, needed[pc - body.start])?;
                f.ins().jump(next, &args);
            }
            let Some((b, params)) = out.labels.get(&pc) else {
                continue;
            };
            f.switch_to_block(*b);
            r = params.clone();
            for &(slot, reg) in &fixed {
                if r.locals[slot].0 == Ref {
                    r.locals[slot] = reg;
                }
            }
            live = true;
        }
        if !live {
            continue;
        }
        if backward(ins) {
            backedge |= ins.dest == Some(body.start);
            let entry = if restart(ins) { Some(0) } else { array_entry };
            out.loop_poll(f, &mut r, ins, entry, needed[pc - body.start])?;
        }
        if op == 0xb6
            && out.optimized
            && !out.concurrent_gc
            && instructions
                .get(pos + 1)
                .is_some_and(|next| next.op == 0x53 && !labels.contains(&next.pc))
            && concat::store_join(f, out, program, body, &mut r, ins).is_some()
        {
            skip = pos + 2;
            continue;
        }
        if op == 0xb6
            && out.optimized
            && !out.concurrent_gc
            && pos >= 2
            && concat::after_reset(
                program,
                body.class,
                &instructions[pos.saturating_sub(14)..pos],
            )
        {
            if let Some(count) =
                concat::emit(f, out, program, body, &mut r, &instructions[pos..], &labels)
            {
                skip = pos + count;
                continue;
            }
        }
        match op {
            0 => {}
            1..=0x14 => {
                // 内联方法直接返回 null 的分支通常比正常数据路径短。留给原循环处理。
                if out.optimize_loop
                    && op == 1
                    && body.join.is_some()
                    && instructions
                        .get(pos + 1)
                        .is_some_and(|next| next.op == 0xb0)
                {
                    out.loops.misses.push(f.current_block()?);
                }
                if let Some(reg) = constant(f, ins, class, program) {
                    if reg.0 == Ref && matches!(op, 0x12 | 0x13) {
                        let ty = match class.constant_pool.get(ins.arg as usize)? {
                            Cp::String(_) => "Ljava/lang/String;",
                            Cp::Class(_) => "Ljava/lang/Class;",
                            _ => return None,
                        };
                        out.known_types.insert(reg.1, ty.into());
                    }
                    r.stack.push(reg);
                } else {
                    if matches!(op, 0x12 | 0x13)
                        && matches!(
                            class.constant_pool.get(ins.arg as usize),
                            Some(Cp::String(_) | Cp::Class(_))
                        )
                    {
                        out.waiting
                            .push(Dependency::Literal(class.id, ins.arg as u16));
                    }
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                }
            }
            // 小方法先沿用已有的一层内联，再往下直接调用本方法的机器码。
            0xb8 if out.recursive.is_some()
                && (!out.parents.is_empty() || body.code.len() > 64) =>
            {
                out.call_self(f, &mut r, pc)?;
            }
            0xba if program.tiered && out.lambda(f, &mut r, body, pc)? => {}
            0xc2 | 0xc3 => {
                let before = r.clone();
                let id = r.pop(Ref)?;
                let enter = op == 0xc2;
                out.monitor(f, &before, pc, id, enter);
                if enter && can_resume {
                    out.after_instruction(f, class, ins, &mut r, &before, true)?;
                    out.last_array = None;
                }
            }
            0xb6..=0xba if can_resume => {
                let before = r.clone();
                let exits = out.exits.len();
                let outcome = if op <= 0xb9 {
                    inline(f, &mut r, out, program, body, ins)?
                } else {
                    // 动态链接仍由解释器执行，成功才从下一条继续。
                    Inline::Unavailable
                };
                if matches!(outcome, Inline::Unavailable) {
                    out.spill(f, &before, pc, ResumeKind::Unsupported);
                }
                if exits != out.exits.len() || !matches!(outcome, Inline::Continue) {
                    out.after_instruction(
                        f,
                        class,
                        ins,
                        &mut r,
                        &before,
                        matches!(outcome, Inline::Continue),
                    )?;
                    out.last_array = None;
                }
            }
            0xb6..=0xb9 => match inline(f, &mut r, out, program, body, ins)? {
                Inline::Unavailable if out.recursive.is_some() => out.call_self(f, &mut r, pc)?,
                Inline::Unavailable => {
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                }
                Inline::Exited => live = false,
                Inline::Continue => {}
            },
            0xb2..=0xb5 if op != 0xb3 || program.tiered => {
                let Some((field, k, volatile)) = Field::resolve(
                    program.classes,
                    class,
                    ins.arg as u16,
                    op,
                    body.constructor,
                    &mut out.waiting,
                ) else {
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                    continue;
                };
                // volatile 读写前后的普通字段也不能跨迭代复用。
                out.loops.has_volatile |= volatile;
                out.field(f, &mut r, ins, field, k)?;
            }
            0xc0 | 0xc1 => {
                let name = class.class_name_at(ins.arg as u16)?;
                let Some((target, rank, _)) = component(program.classes, class, ins.arg as u16)
                else {
                    out.waiting.push(Dependency::Type(class.id, ins.arg as u16));
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                    continue;
                };
                let before = r.clone();
                let id = r.pop(Ref)?;
                if op == 0xc1 {
                    out.access(
                        f,
                        &before,
                        pc,
                        Operation::InstanceOf(TypeCheck::new(name.clone(), class.loader)),
                        id,
                    );
                    r.stack.push(read(f, out.slots, 0, Int));
                } else {
                    // 泛型集合返回的对象常和强转目标完全相同。子类、数组和 null 走完整检查。
                    let cast = Operation::Cast(TypeCheck::new(name.clone(), class.loader));
                    if program.optimized
                        && rank == 0
                        && !program.classes[target as usize].is_interface()
                    {
                        let slow = f.create_block();
                        let done = f.create_block();
                        let checked = out.receiver(f, &before, pc, id, target, Some(slow));
                        // 强转后紧跟字段读取或实例调用时传递偏移。
                        let reuse = instructions.get(pos + 1).is_some_and(|next| {
                            matches!(next.op, 0xb4 | 0xb6 | 0xb9) && !labels.contains(&next.pc)
                        });
                        if reuse {
                            let offset = f.append_block_param(done, I64);
                            out.last_cast = Some((done, Receiver { offset, ..checked }));
                            f.ins().jump(done, &[checked.offset.into()]);
                        } else {
                            f.ins().jump(done, &[]);
                        }
                        f.switch_to_block(slow);
                        out.access(f, &before, pc, cast, id);
                        if reuse {
                            // 子类也能通过强转，但仍须按实际类型分派。null 在调用处抛异常。
                            let unknown = f.ins().iconst(I64, UNKNOWN_OFFSET);
                            f.ins().jump(done, &[unknown.into()]);
                        } else {
                            f.ins().jump(done, &[]);
                        }
                        f.switch_to_block(done);
                    } else if out.optimized && rank == 0 && class.loader.namespace() == 0 {
                        // 接口无法按单个目标类号判断。沿用引用参数的带版本正向缓存。
                        let check = TypeCheck::new(format!("L{name};"), class.loader);
                        out.access(f, &before, pc, Operation::Descriptor(check), id);
                    } else {
                        out.access(f, &before, pc, cast, id);
                    }
                    r.stack.push(Reg(Ref, id));
                }
            }
            0xbb..=0xbd => {
                if op == 0xbb && out.optimized {
                    if let Some(count) =
                        concat::emit(f, out, program, body, &mut r, &instructions[pos..], &labels)
                    {
                        skip = pos + count;
                        continue;
                    }
                }
                let Some(operation) = program.allocation(class, ins, &mut out.waiting) else {
                    out.spill(f, &r, pc, ResumeKind::Unsupported);
                    live = false;
                    continue;
                };
                if out.optimized && !out.concurrent_gc {
                    if let Operation::Object(class) = operation {
                        let result = out.new_instance(f, &r, pc, class);
                        r.stack.push(result);
                        if r.depth() > body.max_stack as usize {
                            return None;
                        }
                        continue;
                    }
                }
                let before = r.clone();
                let len = if op == 0xbb {
                    f.ins().iconst(I32, 0)
                } else {
                    r.pop(Int)?
                };
                let fresh = match operation {
                    Operation::Object(class) if out.optimize_loop => Some(class),
                    _ => None,
                };
                let outer = match operation {
                    Operation::BasicArray(atype) => program.heap.outer_array_tag(0, atype, 1),
                    Operation::ReferenceArray { class, rank, atype } => {
                        program.heap.outer_array_tag(class, atype, rank)
                    }
                    _ => None,
                };
                let done = tlab::array(f, out, &operation, len);
                out.access(f, &before, pc, operation, len);
                let mut result = read(f, out.slots, 0, Ref);
                if let Some(done) = done {
                    f.ins().jump(done, &[result.1.into()]);
                    f.switch_to_block(done);
                    result = Reg(Ref, f.block_params(done)[0]);
                }
                if op != 0xbb {
                    out.fresh_arrays.insert(result.1, outer);
                }
                if let Some(class) = fresh {
                    out.scalars.start(f, &out.classes[class], result.1);
                }
                r.stack.push(result);
            }
            0xb3 | 0xbf | 0xba => {
                out.spill(f, &r, pc, ResumeKind::Unsupported);
                live = false;
            }
            0x15..=0x2d | 0x36..=0x4e => {
                local(&mut r, ins)?;
                if loop_body && !out.labels.is_empty() && matches!(op, 0x19 | 0x2a..=0x2d) {
                    let (_, slot) = local_slot(ins);
                    // 只给检查缓存提供候选，重入和分支合并后仍使用当前的对象引用。
                    if written[slot].is_none()
                        || loop_start.is_some_and(|head| pc >= head && written[slot] < Some(head))
                    {
                        out.guards.stable.insert(r.stack.last()?.1);
                    }
                }
            }

            0x2e..=0x35 | 0x4f..=0x56 | 0xbe => out.array(f, &mut r, ins)?,
            0x57 | 0x59 => {
                let top = *r.stack.last()?;
                if top.0.wide() {
                    return None;
                }
                if op == 0x57 {
                    r.stack.pop();
                } else {
                    r.stack.push(top);
                }
            }
            0x5a => {
                let n = r.stack.len();
                if n < 2 || r.stack[n - 2..].iter().any(|v| v.0.wide()) {
                    return None;
                }
                r.stack.insert(n - 2, r.stack[n - 1]);
            }
            0x58 | 0x5c => {
                let n = r.stack.len();
                let count = if r.stack.last()?.0.wide() {
                    1
                } else {
                    if r.stack.get(n.checked_sub(2)?)?.0.wide() {
                        return None;
                    }
                    2
                };
                if op == 0x58 {
                    r.stack.truncate(n - count);
                } else {
                    r.stack.extend_from_within(n - count..);
                }
            }
            0x5f => {
                let n = r.stack.len();
                if n < 2 || r.stack[n - 2..].iter().any(|x| x.0.wide()) {
                    return None;
                }
                r.stack.swap(n - 1, n - 2);
            }
            0x60..=0x83 => math(f, &mut r, ins, out)?,
            0x84 => {
                let i = (ins.arg as u32 >> 16) as usize;
                let v = f.ins().iadd_imm(r.get(i, Int)?, ins.arg as i16 as i64);
                r.set(i, Reg(Int, v))?;
            }
            0x85..=0x98 => convert(f, &mut r, op)?,
            0x99..=0xa6 | 0xc6 | 0xc7 => {
                let test = condition(f, &mut r, op)?;
                let target = ins.dest?;
                let (taken, args) = out.edge(f, target, &r, needed[target - body.start])?;
                let next = f.create_block();
                if out.optimize_loop {
                    let block = f.current_block()?;
                    if matches!(op, 0xc6 | 0xc7) {
                        out.loops.null_edges.insert(block, usize::from(op == 0xc7));
                    } else if let Some(side) = program
                        .classes
                        .branches
                        .as_ref()
                        .and_then(|p| p.cold_side(class.id, body.method_id, pc))
                    {
                        out.loops.cold_edges.insert(block, side);
                    }
                }
                f.ins().brif(test, taken, &args, next, &[]);
                f.switch_to_block(next);
            }
            0xa7 | 0xc8 | 0xaa | 0xab => {
                if matches!(op, 0xaa | 0xab) {
                    let key = r.pop(Int)?;
                    for &(case, target) in &ins.cases {
                        let eq = f.ins().icmp_imm(IntCC::Equal, key, case as i64);
                        let (taken, args) = out.edge(f, target, &r, needed[target - body.start])?;
                        let next = f.create_block();
                        f.ins().brif(eq, taken, &args, next, &[]);
                        f.switch_to_block(next);
                    }
                }
                let target = ins.dest?;
                let (dest, args) = out.edge(f, target, &r, needed[target - body.start])?;
                let edge = f.ins().jump(dest, &args);
                if target < pc && matches!(op, 0xa7 | 0xc8) {
                    out.loops.backedges.push((out.parents.len(), edge));
                }
                live = false;
            }
            0xac..=0xb1 if osr => {
                // 循环可能直接 return。保留返回值，让解释器按原指令弹帧和解锁。
                out.spill(f, &r, pc, ResumeKind::LoopEnd);
                live = false;
            }
            0xac..=0xb1 => {
                returns = true;
                // 内联和机器码之间直接调用都可能不经过解释器的 return。
                // 没有实例 final 字段的类（尤其是 Object）不需要冻结。
                if body.constructor
                    && class.field_info.values().any(|field| {
                        use crate::classfile::class::FieldAccessFlag as Flag;
                        Flag::Final.is_set(field.access_flag)
                            && !Flag::Static.is_set(field.access_flag)
                    })
                {
                    f.ins().fence();
                }
                if let Some((join, ret)) = body.join {
                    inline_return(f, out, &r, ins, join, ret, class.loader)?;
                    live = false;
                    continue;
                }
                // 直接返回不再经过 Rust。先验证实际返回种类和引用，失败则在 return 恢复。
                if out.typed && out.optimized {
                    let method = class.method_info.get(body.method_id as usize)?;
                    let ret = method.descriptor.rsplit_once(')')?.1;
                    if op == 0xb1 {
                        if ret != "V" {
                            return None;
                        }
                    } else if Kind::descriptor(ret)? != TYPES[(op - 0xac) as usize] {
                        return None;
                    } else if op == 0xb0 {
                        let Reg(Ref, value) = *r.stack.last()? else {
                            return None;
                        };
                        out.access(
                            f,
                            &r,
                            pc,
                            Operation::Descriptor(TypeCheck::new(ret, class.loader)),
                            value,
                        );
                    }
                }
                let (result, value) = if op == 0xb1 {
                    (None, None)
                } else {
                    let k = TYPES[(op - 0xac) as usize];
                    let v = bits(f, Reg(k, r.pop(k)?));
                    (Some(k), Some(v))
                };
                if !r.stack.is_empty() {
                    return None;
                }
                // 正常返回的短循环也要累计回跳，否则每次只算一次方法调用。
                if program.tiered && !program.optimized {
                    let remaining = f.ins().uextend(I64, r.fuel);
                    f.ins().store(
                        MemFlagsData::new(),
                        remaining,
                        out.slots,
                        (SLOTS * 8) as i32,
                    );
                }
                out.finish(f, Exit::Return(pc, op, result), value);
                live = false;
            }
            _ => return None,
        }
        if r.depth() > body.max_stack as usize {
            return None;
        }
    }
    if live {
        // do-while 尾部的条件跳转可以直接落到循环之后。
        if !osr || end >= body.code.len() {
            return None;
        }
        out.spill(f, &r, end, ResumeKind::LoopEnd);
    }
    if let Some((block, regs)) = out.labels.get(&end).cloned() {
        if !osr || end >= body.code.len() {
            return None;
        }
        f.switch_to_block(block);
        out.spill(f, &regs, end, ResumeKind::LoopEnd);
    }
    if out
        .labels
        .values()
        .any(|(block, _)| !f.func.layout.is_block_inserted(*block))
    {
        return None;
    }
    Some(if osr { backedge } else { returns })
}

// Cranelift 按模块释放可执行内存。每个成功编译的入口独占一个模块。
pub(super) struct CodeMemory(std::sync::Mutex<Option<JITModule>>);

impl Drop for CodeMemory {
    fn drop(&mut self) {
        if let Some(module) = self.0.get_mut().unwrap().take() {
            // SAFETY: 最后一个 Arc 释放时已没有线程执行这段代码。
            // 调用方只保留方法编号，不持有其他模块的机器码指针。
            unsafe { module.free_memory() };
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Backend {
    tiered: bool,
    optimized: bool,
    call_conv: CallConv,
    flags: &'static [(&'static str, &'static str)],
}

impl Backend {
    pub fn new(startup: bool, tiered: bool) -> Result<Self, String> {
        // 快速启动减少每次编译的优化轮数，保留 Cranelift 的 IR 校验。
        let flags: &'static [_] = if startup {
            &[("opt_level", "none"), ("regalloc_algorithm", "single_pass")]
        } else {
            &[("opt_level", "speed")]
        };
        let call_conv = new_module(flags)?.isa().default_call_conv();
        Ok(Self {
            call_conv,
            flags,
            tiered,
            optimized: !startup,
        })
    }
}

fn new_module(flags: &[(&str, &str)]) -> Result<JITModule, String> {
    JITBuilder::with_flags(flags, cranelift_module::default_libcall_names())
        .map(JITModule::new)
        .map_err(|e| format!("JIT initialization failed: {e}"))
}

// 前端仅在 Java 线程中借用堆和解析缓存。排队后只留下有所有权的 IR、编号和元数据。
pub(super) struct Prepared {
    memory: CodeMemory,
    ctx: cranelift_codegen::Context,
    id: cranelift_module::FuncId,
    adapter: Option<cranelift_module::FuncId>,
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
    if end.checked_sub(frame.pc).ok_or("invalid-range")? > 2048
        || frame.local.len() + frame.max_stack as usize > SLOTS
    {
        return Err("size-limit".into());
    }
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
    let mut ctx = cranelift_codegen::Context::new();
    ctx.func.signature.call_conv = backend.call_conv;
    ctx.func
        .signature
        .params
        .extend([I64, I64, I64].map(AbiParam::new));
    ctx.func.signature.returns.push(AbiParam::new(I32));
    let mut memory = CodeMemory(std::sync::Mutex::new(Some(
        new_module(backend.flags).map_err(|_| "backend")?,
    )));
    let module = memory.0.get_mut().unwrap().as_mut().ok_or("backend")?;
    let id = module
        .declare_anonymous_function(&ctx.func.signature)
        .map_err(|_| "backend")?;
    let recursive = if handlers.is_empty() && !osr && frame.pc == 0 && frame.code.len() == end {
        recursion::DirectCall::detect(frame, classes, &input, || {
            module.declare_func_in_func(id, &mut ctx.func)
        })
    } else {
        None
    };
    // 递归专用入口仍使用原签名。其余方法在解释器和编译代码之间共用一个方法体。
    let (id, adapter) =
        if backend.tiered && !osr && !lock_receiver && recursive.is_none() && input.len() <= 64 {
            ctx.func.signature = abi::signature(backend.call_conv, input.iter().copied());
            let typed = module
                .declare_anonymous_function(&ctx.func.signature)
                .map_err(|_| "signature")?;
            (typed, Some(id))
        } else {
            (id, None)
        };
    let mut builder = FunctionBuilderContext::new();
    let mut f = FunctionBuilder::new(&mut ctx.func, &mut builder);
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
        module,
        &mut input,
    )?;
    f.finalize();
    log::debug!(
        "{}.{}, pc {}..{}\n{}",
        frame.class_name,
        frame.method_name,
        frame.pc,
        end,
        ctx.func.display()
    );
    Ok(Prepared {
        memory,
        ctx,
        id,
        adapter,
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
            mut memory,
            mut ctx,
            id,
            adapter,
            lock_receiver,
            input,
            preserve_locals,
            return_type,
            translation:
                Translation {
                    mut kernel,
                    exits,
                    operations,
                    continuations,
                    eliminated,
                    unresolved,
                },
        } = self;
        let module = memory.0.get_mut().unwrap().as_mut().ok_or("backend")?;
        let mut size = 0;
        if let Some((loop_id, loop_ctx)) = &mut kernel {
            module
                .define_function(*loop_id, loop_ctx)
                .map_err(|_| "loop-body")?;
            size += loop_ctx
                .compiled_code()
                .ok_or("loop-body")?
                .code_buffer()
                .len();
        }
        module
            .define_function(id, &mut ctx)
            .map_err(|_| "backend")?;
        size += ctx.compiled_code().ok_or("backend")?.code_buffer().len();
        if let Some(entry) = adapter {
            size += abi::adapter(module, id, entry, &input)?;
        }
        module.finalize_definitions().map_err(|_| "backend")?;
        // SAFETY: 上述唯一签名是 (slots 指针, Heap 指针, 调用表指针) -> i32，两种目标平台均为 64 位。
        let entry = unsafe {
            std::mem::transmute::<*const u8, Entry>(
                module.get_finalized_function(adapter.unwrap_or(id)),
            )
        };
        let typed = adapter.map(|_| module.get_finalized_function(id) as usize);
        Ok(Compiled {
            reported: false.into(),
            resumed: false.into(),
            continuations,
            _memory: memory,
            entry,
            typed,
            lock_receiver,
            _operations: operations,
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
