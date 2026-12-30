//! Tomato 的寄存器中间表示。每个值只定义一次，跳转时给目标块传参。
//! 只有跨迭代的检查缓存、标量缓存和重试计数使用可写的局部槽。
mod address;
mod dominance;
mod references;
pub use dominance::DominatorTree;

use std::fmt::Write;
use Type::*;

pub type Block = usize;
pub type Inst = usize;
pub type Value = usize;
pub type Variable = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
}
impl Type {
    pub fn bytes(self) -> u32 {
        match self {
            I8 => 1,
            I16 => 2,
            I32 | F32 => 4,
            I64 | F64 => 8,
        }
    }
    pub fn bits(self) -> u32 {
        self.bytes() * 8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IntCC {
    Equal,
    NotEqual,
    SignedLessThan,
    SignedGreaterThanOrEqual,
    SignedGreaterThan,
    SignedLessThanOrEqual,
    UnsignedGreaterThanOrEqual,
    UnsignedLessThan,
    UnsignedGreaterThan,
    UnsignedLessThanOrEqual,
}
impl IntCC {
    pub fn complement(self) -> Self {
        use IntCC::*;
        match self {
            Equal => NotEqual,
            NotEqual => Equal,
            SignedLessThan => SignedGreaterThanOrEqual,
            SignedGreaterThanOrEqual => SignedLessThan,
            SignedGreaterThan => SignedLessThanOrEqual,
            SignedLessThanOrEqual => SignedGreaterThan,
            UnsignedLessThan => UnsignedGreaterThanOrEqual,
            UnsignedGreaterThanOrEqual => UnsignedLessThan,
            UnsignedGreaterThan => UnsignedLessThanOrEqual,
            UnsignedLessThanOrEqual => UnsignedGreaterThan,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatCC {
    Equal,
    NotEqual,
    GreaterThan,
    GreaterThanOrEqual,
    UnorderedOrGreaterThan,
    UnorderedOrGreaterThanOrEqual,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Memory {
    Plain,
    Java, // 对齐的普通 Java 槽。可变，不参与只读表达式消除。
    ReadOnly,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Body,
    Kernel(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    Iconst(i64),
    Iadd,
    IaddScaled(u8), // base + (index << shift)，32 位下标先零扩展
    Isub,
    Imul,
    Ineg,
    Iabs,
    Clz,
    ReverseBits,
    ReverseBytes,
    RotateRight,
    BitCount,
    Sqrt,
    Floor,
    Ceil,
    Rint,
    Sdiv,
    Srem,
    Udiv,
    Ishl,
    Ushr,
    Sshr,
    Band,
    Bor,
    Bxor,
    Smin,
    Smax,
    Umin,
    Umax,
    Icmp(IntCC),
    Select,
    Ireduce,
    Sextend,
    Uextend,
    Bitcast,
    Fadd,
    Fsub,
    Fmul,
    Fdiv,
    Fneg,
    Fcmp(FloatCC),
    FromInt,
    ToInt,
    FloatWidth,
    Load(i32, Memory),
    LoadIndexed, // 32 位数组元素，base + index * 4
    Store(i32),
    Load16(i32),
    Store16(i32),
    AtomicLoad,
    GcFlag,   // 地址固定，内容可能在两次对象访问之间改变。
    StartBit, // 对象起始位。只返回编号选中的位，不能缓存整个位图字。
    AtomicStore,
    AtomicCas,
    AtomicMaskedStore,
    AtomicOr,
    Fence,
    Read(Variable),
    Write(Variable),
    Call(Target),
    Indirect, // 调用宿主的 extern "C" 辅助函数
    JavaCall, // 调用另一段机器码，返回退出编号和 Java 结果
    Jump,
    JumpTable,
    Brif,
    Return,
}

#[derive(Debug)]
pub struct BlockCall {
    pub block: Block,
    pub args: Vec<Value>,
}
#[derive(Debug)]
pub struct Node {
    pub op: Op,
    pub args: Vec<Value>,
    pub results: Vec<Value>,
    pub edges: Vec<BlockCall>,
    owner: Block,
}
impl Node {
    pub fn inputs(&self) -> impl Iterator<Item = Value> + '_ {
        self.args
            .iter()
            .chain(self.edges.iter().flat_map(|e| &e.args))
            .copied()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ValueDef {
    Param(Block),
    Result(Inst),
}
impl ValueDef {
    pub fn inst(self) -> Option<Inst> {
        if let Self::Result(i) = self {
            Some(i)
        } else {
            None
        }
    }
}

#[derive(Default)]
pub struct BasicBlock {
    pub params: Vec<Value>,
    pub code: Vec<Inst>,
    pub cold: bool,
    position: Option<usize>,
}

#[derive(Default)]
pub struct Function {
    pub params: Vec<Type>,
    pub blocks: Vec<BasicBlock>,
    pub insts: Vec<Node>,
    pub variables: Vec<Type>,
    values: Vec<(Type, ValueDef)>,
    references: Vec<references::Check>,
    pub reference_bounds: std::collections::HashSet<Value>,
    order: Vec<Block>,
    current: Option<Block>,
    before: Option<usize>,
}

macro_rules! binary {
    ($($name:ident: $op:ident),*) => {$(
        pub fn $name(&mut self,a:Value,b:Value)->Value {
            self.result(Op::$op,&[a,b], self.value_type(a))
        }
    )*};
}
macro_rules! immediate {
    ($($name:ident: $op:ident),*) => {$(
        pub fn $name(&mut self,a:Value,n:i64)->Value {
            let b=self.iconst(self.value_type(a),n);
            self.$op(a,b)
        }
    )*};
}
macro_rules! convert {
    ($($name:ident: $op:ident),*) => {$(
        pub fn $name(&mut self,t:Type,a:Value)->Value {
            self.result(Op::$op,&[a],t)
        }
    )*};
}

impl Function {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn create_block(&mut self) -> Block {
        let b = self.blocks.len();
        self.blocks.push(BasicBlock::default());
        b
    }
    pub fn append_block_param(&mut self, b: Block, t: Type) -> Value {
        let v = self.values.len();
        self.values.push((t, ValueDef::Param(b)));
        self.blocks[b].params.push(v);
        v
    }
    pub fn append_block_params_for_function_params(&mut self, b: Block) {
        for i in 0..self.params.len() {
            self.append_block_param(b, self.params[i]);
        }
    }
    pub fn switch_to_block(&mut self, b: Block) {
        if self.blocks[b].position.is_none() {
            self.blocks[b].position = Some(self.order.len());
            self.order.push(b);
        }
        self.current = Some(b);
        self.before = None;
    }
    pub fn at_bottom(&mut self, b: Block) -> &mut Self {
        self.switch_to_block(b);
        self
    }
    pub fn at_first_inst(&mut self, b: Block) -> &mut Self {
        self.switch_to_block(b);
        self.before = Some(0);
        self
    }
    pub fn at_inst(&mut self, i: Inst) -> &mut Self {
        let b = self.insts[i].owner;
        self.switch_to_block(b);
        self.before = self.blocks[b].code.iter().position(|&j| j == i);
        self
    }
    pub fn set_cold_block(&mut self, b: Block) {
        self.blocks[b].cold = true;
    }
    pub fn block_params(&self, b: Block) -> &[Value] {
        &self.blocks[b].params
    }
    pub fn current_block(&self) -> Option<Block> {
        self.current
    }
    pub fn is_block_inserted(&self, b: Block) -> bool {
        self.blocks[b].position.is_some()
    }
    pub fn entry_block(&self) -> Option<Block> {
        self.order.first().copied()
    }
    pub fn next_block(&self, b: Block) -> Option<Block> {
        self.order.get(self.blocks[b].position? + 1).copied()
    }
    pub fn blocks(&self) -> impl Iterator<Item = Block> + '_ {
        self.order.iter().copied()
    }
    pub fn block_insts(&self, b: Block) -> impl DoubleEndedIterator<Item = Inst> + '_ {
        self.blocks[b].code.iter().copied()
    }
    pub fn last_inst(&self, b: Block) -> Option<Inst> {
        self.blocks[b].code.last().copied()
    }
    pub fn inst_block(&self, i: Inst) -> Option<Block> {
        let b = self.insts[i].owner;
        (b != usize::MAX).then_some(b)
    }
    pub fn num_values(&self) -> usize {
        self.values.len()
    }
    pub fn value_type(&self, v: Value) -> Type {
        self.values[v].0
    }
    pub fn value_def(&self, v: Value) -> ValueDef {
        self.values[v].1
    }
    pub fn inst_args(&self, i: Inst) -> &[Value] {
        &self.insts[i].args
    }
    pub fn inst_values(&self, i: Inst) -> impl Iterator<Item = Value> + '_ {
        self.insts[i].inputs()
    }
    pub fn inst_results(&self, i: Inst) -> &[Value] {
        &self.insts[i].results
    }
    pub fn result_types(&self, i: Inst) -> Vec<Type> {
        self.inst_results(i)
            .iter()
            .map(|&v| self.value_type(v))
            .collect()
    }
    pub fn first_result(&self, i: Inst) -> Value {
        self.insts[i].results[0]
    }
    pub fn constant(&self, v: Value) -> Option<i64> {
        let i = self.value_def(v).inst()?;
        let Op::Iconst(n) = self.insts[i].op else {
            return None;
        };
        let shift = 64 - self.value_type(v).bits();
        Some((n << shift) >> shift)
    }
    pub fn emit(&mut self, op: Op, args: &[Value], types: &[Type]) -> Inst {
        let owner = self.current.expect("missing basic block");
        let i = self.insts.len();
        let results = types
            .iter()
            .map(|&ty| {
                let v = self.values.len();
                self.values.push((ty, ValueDef::Result(i)));
                v
            })
            .collect();
        self.insts.push(Node {
            op,
            args: args.to_vec(),
            results,
            edges: vec![],
            owner,
        });
        let code = &mut self.blocks[owner].code;
        if let Some(n) = self.before.as_mut() {
            code.insert(*n, i);
            *n += 1;
        } else {
            code.push(i);
        }
        i
    }
    pub fn rewrite(&mut self, i: Inst, op: Op, args: &[Value]) {
        self.insts[i].op = op;
        self.insts[i].args = args.to_vec();
    }
    pub fn remove_inst(&mut self, i: Inst) {
        let b = self.insts[i].owner;
        self.blocks[b].code.retain(|&j| i != j);
        self.insts[i].owner = usize::MAX;
    }
    pub(super) fn result(&mut self, op: Op, args: &[Value], ty: Type) -> Value {
        let i = self.emit(op, args, &[ty]);
        self.first_result(i)
    }
    pub fn jump(&mut self, b: Block, args: &[Value]) -> Inst {
        let i = self.emit(Op::Jump, &[], &[]);
        self.insts[i].edges.push(BlockCall {
            block: b,
            args: args.to_vec(),
        });
        i
    }
    pub fn brif(&mut self, test: Value, yes: Block, a: &[Value], no: Block, b: &[Value]) -> Inst {
        let i = self.emit(Op::Brif, &[test], &[]);
        self.insts[i].edges = vec![
            BlockCall {
                block: yes,
                args: a.to_vec(),
            },
            BlockCall {
                block: no,
                args: b.to_vec(),
            },
        ];
        i
    }
    pub fn redirect(&mut self, i: Inst, branch: Option<(Value, Block)>, target: Block) {
        let node = &mut self.insts[i];
        node.edges = vec![BlockCall {
            block: target,
            args: vec![],
        }];
        if let Some((test, no)) = branch {
            node.args = vec![test];
            node.op = Op::Brif;
            node.edges.push(BlockCall {
                block: no,
                args: vec![],
            });
        }
    }
    pub fn call(&mut self, target: Target, args: &[Value], results: &[Type]) -> Inst {
        self.emit(Op::Call(target), args, results)
    }
    pub fn indirect(&mut self, addr: Value, args: &[Value], results: &[Type]) -> Inst {
        let mut inputs = vec![addr];
        inputs.extend(args);
        self.emit(Op::Indirect, &inputs, results)
    }
    pub fn return_(&mut self, args: &[Value]) {
        self.emit(Op::Return, args, &[]);
    }
    pub fn declare_var(&mut self, t: Type) -> Variable {
        self.variables.push(t);
        self.variables.len() - 1
    }
    pub fn def_var(&mut self, v: Variable, x: Value) {
        self.emit(Op::Write(v), &[x], &[]);
    }
    pub fn use_var(&mut self, v: Variable) -> Value {
        self.result(Op::Read(v), &[], self.variables[v])
    }

    binary!(iadd:Iadd,isub:Isub,imul:Imul,sdiv:Sdiv,udiv:Udiv,srem:Srem,ishl:Ishl,sshr:Sshr,ushr:Ushr,
        band:Band,bor:Bor,bxor:Bxor,smax:Smax,smin:Smin,umax:Umax,umin:Umin,
        fadd:Fadd,fsub:Fsub,fmul:Fmul,fdiv:Fdiv);
    immediate!(iadd_imm:iadd,imul_imm:imul,band_imm:band,ishl_imm:ishl,ushr_imm:ushr);
    convert!(ireduce:Ireduce,uextend:Uextend,sextend:Sextend,fcvt_from_sint:FromInt,fcvt_to_sint_sat:ToInt,
        fpromote:FloatWidth,fdemote:FloatWidth);

    pub fn iconst(&mut self, t: Type, x: i64) -> Value {
        self.result(Op::Iconst(x), &[], t)
    }
    pub fn f32const(&mut self, x: f32) -> Value {
        self.iconst(F32, x.to_bits().into())
    }
    pub fn f64const(&mut self, x: f64) -> Value {
        self.iconst(F64, x.to_bits() as i64)
    }
    pub fn icmp(&mut self, cc: IntCC, a: Value, b: Value) -> Value {
        self.result(Op::Icmp(cc), &[a, b], I32)
    }
    pub fn icmp_imm(&mut self, cc: IntCC, a: Value, n: i64) -> Value {
        let b = self.iconst(self.value_type(a), n);
        self.icmp(cc, a, b)
    }
    pub fn fcmp(&mut self, cc: FloatCC, a: Value, b: Value) -> Value {
        self.result(Op::Fcmp(cc), &[a, b], I32)
    }
    pub fn select(&mut self, test: Value, a: Value, b: Value) -> Value {
        self.result(Op::Select, &[test, a, b], self.value_type(a))
    }
    pub fn bitcast(&mut self, t: Type, v: Value) -> Value {
        self.result(Op::Bitcast, &[v], t)
    }
    pub fn ineg(&mut self, a: Value) -> Value {
        self.result(Op::Ineg, &[a], self.value_type(a))
    }
    pub fn iabs(&mut self, a: Value) -> Value {
        self.result(Op::Iabs, &[a], self.value_type(a))
    }
    pub fn fneg(&mut self, a: Value) -> Value {
        self.result(Op::Fneg, &[a], self.value_type(a))
    }
    pub fn load(&mut self, t: Type, m: Memory, ptr: Value, offset: i32) -> Value {
        self.result(Op::Load(offset, m), &[ptr], t)
    }
    pub fn store(&mut self, v: Value, ptr: Value, offset: i32) -> Inst {
        self.emit(Op::Store(offset), &[v, ptr], &[])
    }
    pub fn uload16(&mut self, t: Type, ptr: Value, offset: i32) -> Value {
        self.result(Op::Load16(offset), &[ptr], t)
    }
    pub fn istore16(&mut self, v: Value, ptr: Value, offset: i32) {
        self.emit(Op::Store16(offset), &[v, ptr], &[]);
    }
    pub fn atomic_load(&mut self, t: Type, ptr: Value) -> Value {
        self.result(Op::AtomicLoad, &[ptr], t)
    }
    pub fn start_bit(&mut self, ptr: Value, index: Value) -> Value {
        self.result(Op::StartBit, &[ptr, index], I64)
    }
    pub fn atomic_store(&mut self, v: Value, ptr: Value) -> Inst {
        self.emit(Op::AtomicStore, &[v, ptr], &[])
    }
    pub fn atomic_cas(&mut self, ptr: Value, old: Value, new: Value) -> Value {
        self.result(Op::AtomicCas, &[ptr, old, new], self.value_type(old))
    }
    // 在一个 32 位原子字内更新窄字段。value 已经截断并移到 mask 指定的位置。
    pub fn atomic_masked_store(&mut self, ptr: Value, mask: Value, value: Value) {
        debug_assert_eq!(self.value_type(mask), I32);
        debug_assert_eq!(self.value_type(value), I32);
        self.emit(Op::AtomicMaskedStore, &[ptr, mask, value], &[]);
    }
    pub fn atomic_or(&mut self, ptr: Value, mask: Value) {
        self.emit(Op::AtomicOr, &[ptr, mask], &[]);
    }
    pub fn fence(&mut self) {
        self.emit(Op::Fence, &[], &[]);
    }
    pub fn display(&self) -> String {
        let mut s = String::new();
        for b in self.blocks() {
            let _ = writeln!(s, "block{b}({:?})", self.block_params(b));
            for i in self.block_insts(b) {
                let n = &self.insts[i];
                let _ = writeln!(
                    s,
                    "  {:?} = {:?} {:?} {:?}",
                    n.results, n.op, n.args, n.edges
                );
            }
        }
        s
    }
}
