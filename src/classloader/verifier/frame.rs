use super::{Check, Hierarchy};
use std::rc::Rc;
use Type::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Type {
    Top,
    Int,
    Float,
    Long,
    Double,
    Null,
    Ref(Rc<str>),
    // 未初始化的 this 和每一条 new 的结果各自有独立身份。
    This,
    New(u16),
}

impl Type {
    pub fn reference(name: &str) -> Self {
        Ref(name.into())
    }

    pub fn width(&self) -> usize {
        if matches!(self, Long | Double) {
            2
        } else {
            1
        }
    }

    pub fn fits(&self, expected: &Type, types: &Hierarchy) -> bool {
        match (self, expected) {
            (_, Top) | (Null, Ref(_)) => true,
            (Ref(a), Ref(b)) => types.assignable(a, b),
            _ => self == expected,
        }
    }

    pub fn is_reference(&self) -> bool {
        matches!(self, Ref(_) | Null)
    }
}

// 局部变量按槽编号。操作数栈按值保存，另计 long/double 占用的槽数。
#[derive(Clone, Default)]
pub(super) struct Frame {
    pub locals: Rc<Vec<Type>>,
    pub stack: Vec<Type>,
    pub depth: usize,
    pub pending_this: bool,
}

impl Frame {
    pub fn new(locals: &[Type]) -> Self {
        let mut f = Self::default();
        let slots = Rc::make_mut(&mut f.locals);
        for t in locals {
            slots.push(t.clone());
            if t.width() == 2 {
                slots.push(Top);
            }
            f.pending_this |= *t == This;
        }
        f
    }

    pub fn push(&mut self, value: Type) {
        self.depth += value.width();
        self.stack.push(value);
    }

    pub fn pop(&mut self) -> Check<Type> {
        let value = self.stack.pop().ok_or("Operand stack underflow")?;
        self.depth -= value.width();
        Ok(value)
    }

    pub fn expect(&mut self, expected: &Type, types: &Hierarchy) -> Check<()> {
        if !self.pop()?.fits(expected, types) {
            return Err("Bad type on operand stack");
        }
        Ok(())
    }

    pub fn reference(&mut self) -> Check<Type> {
        let v = self.pop()?;
        if v.is_reference() {
            Ok(v)
        } else {
            Err("Expected an initialized reference")
        }
    }

    // 比较对象身份、加锁或解锁不需要读取对象内容。
    pub fn pop_identity(&mut self) -> Check<()> {
        match self.pop()? {
            Ref(_) | Null | This | New(_) => Ok(()),
            _ => Err("Expected reference"),
        }
    }

    pub fn local(&mut self, index: usize, kind: u8, store: bool, limit: u16) -> Check<()> {
        let value = if store {
            self.pop()?
        } else {
            self.locals.get(index).cloned().unwrap_or(Top)
        };
        if !matches!(
            (kind, &value),
            (0, Int) | (1, Long) | (2, Float) | (3, Double) | (4, Ref(_) | Null | This | New(_))
        ) {
            return Err("Bad local variable type");
        }
        let end = index + value.width();
        if end > limit as usize {
            return Err("Local variable index out of bounds");
        }
        if !store {
            self.push(value);
            return Ok(());
        }
        let locals = Rc::make_mut(&mut self.locals);
        if locals.len() < end {
            locals.resize(end, Top);
        }
        if index > 0 && locals[index - 1].width() == 2 {
            locals[index - 1] = Top;
        }
        locals[end - 1] = Top;
        locals[index] = value;
        Ok(())
    }

    pub fn initialize(&mut self, from: &Type, to: Type) {
        if self.locals.contains(from) {
            for slot in Rc::make_mut(&mut self.locals) {
                if slot == from {
                    *slot = to.clone();
                }
            }
        }
        for slot in &mut self.stack {
            if slot == from {
                *slot = to.clone();
            }
        }
        if *from == This {
            self.pending_this = false;
        }
    }

    // dup2_x1 等指令按槽分组。任何一组都不能切开一个 long/double。
    fn group(&mut self, slots: usize) -> Check<Vec<Type>> {
        let end = self
            .depth
            .checked_sub(slots)
            .ok_or("Operand stack underflow")?;
        let mut values = Vec::new();
        while self.depth > end {
            values.push(self.pop()?);
        }
        if self.depth != end {
            return Err("Illegal stack manipulation");
        }
        values.reverse();
        Ok(values)
    }

    pub fn rearrange(&mut self, op: u8) -> Check<()> {
        match op {
            0x57 | 0x58 => {
                self.group((op - 0x56) as usize)?;
            }
            0x59..=0x5e => {
                let top = self.group(if op >= 0x5c { 2 } else { 1 })?;
                let lower = self.group(((op - 0x59) % 3) as usize)?;
                for v in top.iter().chain(&lower).chain(&top) {
                    self.push(v.clone());
                }
            }
            0x5f => {
                let a = self.pop()?;
                let b = self.pop()?;
                if a.width() + b.width() != 2 {
                    return Err("Illegal swap");
                }
                self.push(a);
                self.push(b);
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    pub fn check_locals(&self, target: &Self, types: &Hierarchy) -> Check<()> {
        if self.pending_this && !target.pending_this {
            return Err("Uninitialized this at branch target");
        }
        if Rc::ptr_eq(&self.locals, &target.locals) {
            return Ok(());
        }
        for (i, expected) in target.locals.iter().enumerate() {
            if !self.locals.get(i).unwrap_or(&Top).fits(expected, types) {
                return Err("Inconsistent local variable types at stack map");
            }
        }
        Ok(())
    }

    pub fn check_target(&self, target: &Self, types: &Hierarchy) -> Check<()> {
        self.check_locals(target, types)?;
        if self.stack.len() != target.stack.len()
            || self.depth != target.depth
            || self
                .stack
                .iter()
                .zip(&target.stack)
                .any(|(v, t)| !v.fits(t, types))
        {
            return Err("Inconsistent operand stack at stack map");
        }
        Ok(())
    }

    // 老版本 class 没有 StackMapTable，需要从所有前驱推导入口类型。
    pub fn merge(&mut self, incoming: &Self, types: &Hierarchy) -> Check<bool> {
        if self.stack.len() != incoming.stack.len() || self.depth != incoming.depth {
            return Err("Inconsistent stack height");
        }
        let mut changed = false;
        for (a, b) in self.stack.iter_mut().zip(&incoming.stack) {
            let merged = types.common(a, b);
            if merged == Top {
                return Err("Inconsistent stack types");
            }
            changed |= *a != merged;
            *a = merged;
        }
        for (i, a) in Rc::make_mut(&mut self.locals).iter_mut().enumerate() {
            let merged = types.common(a, incoming.locals.get(i).unwrap_or(&Top));
            changed |= *a != merged;
            *a = merged;
        }
        changed |= !self.pending_this && incoming.pending_this;
        self.pending_this |= incoming.pending_this;
        Ok(changed)
    }
}
