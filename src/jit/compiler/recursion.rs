//! 只读自递归可直接进入自身机器码。每层仍检查接收者和引用参数。
//! 对象引用传递堆编号，只有完全不读堆的基本类型计算可以复用结果。
use super::*;
use crate::jit::runtime::Runtime;

use std::mem::offset_of;

pub(super) const DEPTH: i32 = offset_of!(Runtime, recursion_left) as i32;
const CALLS: i32 = offset_of!(Runtime, calls_left) as i32;

pub(super) struct DirectCall {
    args: Vec<Kind>,
    pub(super) objects: bool,
    instance: bool,
    pub(super) receiver: Option<Receiver>,
    // 已经验证为 null 或精确类型的参数。读取字段时仍检查 null。
    pub(super) nullable: Vec<(Value, usize)>,
    result: Kind,
    return_type: u8,
    base: Option<BaseCase>,
    previous: HashMap<(usize, Vec<Argument>), Previous>,
}

// 终止分支直接返回参数或零值时，调用者可以省掉叶子的机器栈帧。
struct BaseCase {
    test: usize,
    condition: IntCC,
    limit: i64,
    result: Option<usize>,
}

impl BaseCase {
    fn detect(code: &[Instruction], args: &[Kind], result: Kind) -> Option<Self> {
        let parameter = |ins: &Instruction, ty| {
            if !matches!(ins.op, 0x15..=0x2d) {
                return None;
            }
            let (kind, slot) = local_slot(ins);
            let mut start = 0;
            args.iter().position(|&k| {
                let found = slot == start && k == kind && k == ty;
                start += 1 + usize::from(k.wide());
                found
            })
        };
        // 单个引用参数为 null 时无需类型检查。实例调用的 null 接收者必须抛异常。
        let null_leaf = args == [Ref] && code.get(1)?.op == 0xc7;
        let test = parameter(code.first()?, if null_leaf { Ref } else { Int })?;
        let (at, limit) = match code.get(1)?.op {
            0x99..=0x9e | 0xc7 => (1, 0),
            op @ 0x02..=0x08 => (2, i64::from(op) - 3),
            0x10 | 0x11 => (2, i64::from(code[1].arg)),
            _ => return None,
        };
        let branch = code.get(at)?;
        if at == 2 && !matches!(branch.op, 0x9f..=0xa4) {
            return None;
        }
        let condition = branch_condition(branch.op)?;
        let value = code.get(at + 1)?;
        let arg = match (value.op, result) {
            (0x01, Ref) | (0x03, Int) | (0x09, Long) | (0x0b, Float) | (0x0e, Double) => None,
            _ => Some(parameter(value, result)?),
        };
        let mut ret = code.get(at + 2)?;
        if matches!(ret.op, 0xa7 | 0xc8) {
            let dest = ret.dest?;
            ret = code.iter().find(|ins| ins.pc == dest)?;
        }
        (matches!(ret.op, 0xac..=0xb0) && TYPES[(ret.op - 0xac) as usize] == result).then_some(
            Self {
                test,
                condition,
                limit,
                result: arg,
            },
        )
    }
}

// 基本类型的加减常量按 Java 整数溢出规则合并。浮点数等其他表达式只认同一个 SSA 值。
#[derive(PartialEq, Eq, Hash)]
struct Argument(Value, i64);

impl Argument {
    fn new(f: &Function, mut v: Value) -> Self {
        let mut offset = 0i64;
        while let Some(i) = f.value_def(v).inst() {
            let node = &f.insts[i];
            if !matches!(node.op, Op::Iadd | Op::Isub) {
                break;
            }
            let Some(c) = f.constant(node.args[1]) else {
                break;
            };
            offset = if node.op == Op::Iadd {
                offset.wrapping_add(c)
            } else {
                offset.wrapping_sub(c)
            };
            v = node.args[0];
        }
        if f.value_type(v) == I32 {
            offset = i64::from(offset as i32);
        }
        Self(v, offset)
    }
}

struct Previous {
    pass: Block,
    value: Value,
    saved: Option<(Variable, Variable)>,
}

impl Previous {
    // 两个分支未必都执行。只在第一次调用正常返回后设置标记，未命中时仍走原调用。
    fn reuse(&mut self, f: &mut Function) -> Option<Block> {
        let current = f.current_block()?;
        let (valid, data) = *self.saved.get_or_insert_with(|| {
            let valid = f.declare_var(I32);
            let data = f.declare_var(I64);
            f.at_first_inst(self.pass);
            let one = f.iconst(I32, 1);
            f.def_var(data, self.value);
            f.def_var(valid, one);
            f.switch_to_block(current);
            (valid, data)
        });
        let hit = f.create_block();
        let miss = f.create_block();
        let join = f.create_block();
        f.append_block_param(join, I64);
        let ready = f.use_var(valid);
        f.brif(ready, hit, &[], miss, &[]);
        f.switch_to_block(hit);
        let value = f.use_var(data);
        f.jump(join, &[value]);
        f.switch_to_block(miss);
        Some(join)
    }
}

impl DirectCall {
    pub fn initialize(&self, f: &mut Function) {
        for previous in self.previous.values() {
            if let Some((valid, _)) = previous.saved {
                let zero = f.iconst(I32, 0);
                f.def_var(valid, zero);
            }
        }
    }

    pub fn detect(
        frame: &StackFrame,
        classes: &crate::runtime::classes::Classes,
        input: &[Kind],
    ) -> Option<Self> {
        // 限制单层栈空间和工作量。只允许调用自身，不允许循环和可见副作用。
        if frame.code.len() > 256
            || input.len() + frame.max_stack as usize > 32
            || !frame.code.iter().any(|b| matches!(b, 0xb6..=0xb8))
        {
            return None;
        }
        let class = classes.get(frame.class)?;
        let method = class.method_info.get(frame.method_id as usize)?;
        if !class.init.initialized()
            || MethodAccessFlag::Synchronized.is_set(method.access_flag)
            || method.method_name.starts_with('<')
        {
            return None;
        }
        let desc = &method.descriptor;
        let layout = crate::interpreter::instructions::opcode_invoke::parameter_layout(desc)?;
        let ret = desc.rsplit_once(')')?.1;
        let result = Kind::descriptor(ret)?;
        let instance = !MethodAccessFlag::Static.is_set(method.access_flag);
        let mut slot = usize::from(instance);
        if input
            .get(slot + layout.slots..)?
            .iter()
            .any(|&k| k != Empty)
        {
            return None;
        }
        let mut args = Vec::new();
        if instance {
            if input.first() != Some(&Ref) {
                return None;
            }
            args.push(Ref);
        }
        for range in layout.parameters {
            let kind = Kind::descriptor(&desc[range])?;
            if input.get(slot) != Some(&kind) || kind.wide() && input.get(slot + 1) != Some(&Tail) {
                return None;
            }
            args.push(kind);
            slot += 1 + usize::from(kind.wide());
        }
        let mut objects = args.contains(&Ref) || result == Ref;
        let mut found = false;
        let (code, _) = decode(&frame.code, 0, frame.code.len())?;
        for ins in &code {
            if ins.dest.is_some_and(|pc| pc <= ins.pc)
                || ins.cases.iter().any(|&(_, pc)| pc <= ins.pc)
            {
                return None;
            }
            match ins.op {
                0xb6..=0xb8 => {
                    if (ins.op != 0xb8) != instance
                        || (ins.op == 0xb6 && MethodAccessFlag::Private.is_set(method.access_flag))
                        || local_method(class, ins.arg as usize)?.method_id != method.method_id
                    {
                        return None;
                    }
                    found = true;
                }
                0xb4 => {
                    // 失败后可能重读字段，不能重放 volatile 同步或弱引用读屏障。
                    let (field, _, volatile) = Field::resolve(
                        classes,
                        class,
                        ins.arg as u16,
                        ins.op,
                        false,
                        &mut Vec::new(),
                    )?;
                    if volatile
                        || !matches!(
                            field,
                            Field::Instance {
                                referent: false,
                                ..
                            }
                        )
                    {
                        return None;
                    }
                    objects = true;
                }
                0xac..=0xb0 if TYPES[(ins.op - 0xac) as usize] == result => {}
                0..=0x2d | 0x36..=0x4e | 0x57..=0xab | 0xc6..=0xc8 => {}
                _ => return None,
            }
        }
        found.then(|| Self {
            base: if instance || (objects && args != [Ref]) {
                None
            } else {
                BaseCase::detect(&code, &args, result)
            },
            objects,
            instance,
            receiver: None,
            nullable: Vec::new(),
            args,
            result,
            return_type: ret.as_bytes()[0],
            previous: HashMap::new(),
        })
    }
}

impl Output<'_> {
    // 子调用的入口检查失败时，父帧恢复到原 invoke，由解释器执行动态分派。
    pub(super) fn check_recursive_args(
        &mut self,
        f: &mut Function,
        r: &Registers,
        class: &Class,
        method: u16,
    ) -> Option<()> {
        let call = self.recursive.as_ref()?;
        let mut slot = usize::from(call.instance);
        if call.instance {
            let this = self.receiver(f, r, 0, r.get(0, Ref)?, class.id as u32, None);
            self.recursive.as_mut()?.receiver = Some(this);
        }
        let desc = &class.method_info.get(method as usize)?.descriptor;
        let layout = crate::interpreter::instructions::opcode_invoke::parameter_layout(desc)?;
        for range in layout.parameters {
            let ty = &desc[range];
            let kind = Kind::descriptor(ty)?;
            if kind == Ref {
                let id = r.get(slot, Ref)?;
                self.check_recursive_ref(f, r, 0, id, ty, class.loader)?;
            }
            slot += 1 + usize::from(kind.wide());
        }
        Some(())
    }

    pub(super) fn check_recursive_ref(
        &mut self,
        f: &mut Function,
        r: &Registers,
        pc: usize,
        id: Value,
        ty: &str,
        loader: Loader,
    ) -> Option<()> {
        let exact = ty
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .filter(|&name| loader.namespace() == 0 && name != "java/lang/Object")
            .and_then(|name| {
                self.classes.iter().find(|c| {
                    c.loader.namespace() == 0 && c.class_name == name && !c.is_interface()
                })
            });
        if let Some(target) = exact {
            let nonnull = f.create_block();
            let done = f.create_block();
            f.brif(id, nonnull, &[], done, &[]);
            f.switch_to_block(nonnull);
            self.receiver(f, r, pc, id, target.id as u32, None);
            f.jump(done, &[]);
            f.switch_to_block(done);
            self.recursive.as_mut()?.nullable.push((id, target.id));
        } else {
            self.access(
                f,
                r,
                pc,
                Operation::Descriptor(TypeCheck::new(ty, loader)),
                id,
            );
        }
        Some(())
    }

    // 子调用需要解释器时，逐层退回到最外层尚未完成的调用。
    // 只重试该次纯计算，调用前已经求出的其他操作数仍然有效。
    pub(super) fn call_self(
        &mut self,
        f: &mut Function,
        r: &mut Registers,
        pc: usize,
    ) -> Option<()> {
        let call = self.recursive.as_mut()?;
        let start = r.stack.len().checked_sub(call.args.len())?;
        let mut args = vec![self.slots, self.heap, self.table];
        for (&reg, &kind) in r.stack[start..].iter().zip(&call.args) {
            if reg.0 != kind {
                return None;
            }
            args.push(reg.1);
        }
        // 只在同一个机器栈帧内复用同一 Java 深度的纯调用，不能绕过栈溢出检查。
        let key = (!call.objects).then(|| {
            (
                self.parents.len(),
                args[3..].iter().map(|&v| Argument::new(f, v)).collect(),
            )
        });
        let mut join = key
            .as_ref()
            .and_then(|k| call.previous.get_mut(k))
            .and_then(|prev| prev.reuse(f));
        let fail = f.create_block();
        let depth = *f.block_params(f.entry_block()?).last()?;
        let calls = f.load(I32, Memory::Plain, self.table, CALLS);
        let next = f.iadd_imm(calls, -1);
        let ok = f.smin(depth, next);
        let ok = f.icmp_imm(IntCC::SignedGreaterThan, ok, 0);
        let invoke = f.create_block();
        let refill = f.create_block();
        let remaining = f.append_block_param(invoke, I32);
        f.brif(ok, invoke, &[next], refill, &[]);
        f.switch_to_block(refill);
        f.set_cold_block(refill);
        let left = abi::helper(
            f,
            crate::jit::runtime::refill_calls as *const () as usize,
            &[(I64, self.heap), (I64, self.table), (I32, depth)],
            I32,
        );
        f.brif(left, invoke, &[left], fail, &[]);
        f.switch_to_block(invoke);
        let child = f.iadd_imm(depth, -1);
        f.store(remaining, self.table, CALLS);
        if let Some(base) = &call.base {
            let join = *join.get_or_insert_with(|| {
                let b = f.create_block();
                f.append_block_param(b, I64);
                b
            });
            let recurse = f.create_block();
            let simple = match base.result {
                Some(slot) => bits(f, r.stack[start + slot]),
                None => f.iconst(I64, 0),
            };
            let more = f.icmp_imm(base.condition, args[3 + base.test], base.limit);
            f.brif(more, recurse, &[], join, &[simple]);
            f.switch_to_block(recurse);
        }
        args.push(child);
        let (result, return_type) = (call.result, call.return_type);
        let callee = f.call(Target::Body, &args, &[I32, I64]);
        let exit = f.inst_results(callee)[0];
        let value = f.inst_results(callee)[1];
        let success = f.icmp_imm(IntCC::SignedLessThan, exit, 0);
        self.checked(f, success, fail, r, pc);
        let value = if let Some(join) = join {
            f.jump(join, &[value]);
            f.switch_to_block(join);
            f.block_params(join)[0]
        } else {
            value
        };
        if let Some(key) = key {
            self.recursive
                .as_mut()?
                .previous
                .entry(key)
                .or_insert(Previous {
                    pass: f.current_block()?,
                    value,
                    saved: None,
                });
        }
        r.stack.truncate(start);
        let value = from_bits(f, value, result).1;
        r.stack
            .push(Reg(result, narrow_return(f, value, return_type)));
        Some(())
    }
}
