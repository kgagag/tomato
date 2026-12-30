use super::*;
#[derive(Clone, Copy)]
pub(super) struct Reg(pub(super) Kind, pub(super) Value);

#[derive(Clone)]
pub(super) struct Registers {
    pub(super) locals: Vec<Reg>,
    pub(super) stack: Vec<Reg>,
    pub(super) fuel: Value,
}

impl Registers {
    pub(super) fn pop(&mut self, kind: Kind) -> Option<Value> {
        let Reg(k, v) = self.stack.pop()?;
        (k == kind).then_some(v)
    }

    // SSA 中 long/double 只占一个寄存器，dup 指令的深度却按 JVM 槽数计算。
    pub(super) fn duplicate(&mut self, width: usize, below: usize) -> Option<()> {
        pub(super) fn start(values: &[Reg], mut slots: usize) -> Option<usize> {
            let mut i = values.len();
            while slots != 0 {
                i = i.checked_sub(1)?;
                slots = slots.checked_sub(1 + usize::from(values[i].0.wide()))?;
            }
            Some(i)
        }
        let top = start(&self.stack, width)?;
        let base = start(&self.stack[..top], below)?;
        let count = self.stack.len() - top;
        self.stack.extend_from_within(top..);
        self.stack[base..].rotate_right(count);
        Some(())
    }

    pub(super) fn get(&self, i: usize, k: Kind) -> Option<Value> {
        let Reg(kind, v) = *self.locals.get(i)?;
        if k != kind || k.wide() && self.locals.get(i + 1)?.0 != Tail {
            return None;
        }
        Some(v)
    }

    pub(super) fn set(&mut self, i: usize, r: Reg) -> Option<()> {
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

    pub(super) fn depth(&self) -> usize {
        self.stack.iter().map(|v| 1 + usize::from(v.0.wide())).sum()
    }

    pub(super) fn all(&self) -> impl Iterator<Item = &Reg> {
        self.locals.iter().chain(&self.stack)
    }

    pub(super) fn keep_live(&mut self, live: liveness::Live) {
        for (i, reg) in self.locals.iter_mut().enumerate() {
            if !live.contains(i) {
                reg.0 = Empty;
            }
        }
    }
}

// 把寄存器中的原始位写回临时槽，浮点数不能做数值转换。
pub(super) fn bits(f: &mut Function, Reg(k, v): Reg) -> Value {
    match k {
        Float => {
            let x = f.bitcast(I32, v);
            f.uextend(I64, x)
        }
        Double => f.bitcast(I64, v),
        Long => v,
        _ => f.uextend(I64, v),
    }
}

pub(super) fn read(f: &mut Function, ptr: Value, i: usize, k: Kind) -> Reg {
    let raw = f.load(I64, Memory::Plain, ptr, (i * 8) as i32);
    from_bits(f, raw, k)
}

pub(super) fn from_bits(f: &mut Function, raw: Value, k: Kind) -> Reg {
    let v = if k.wide() { raw } else { f.ireduce(I32, raw) };
    Reg(
        k,
        if matches!(k, Float | Double) {
            f.bitcast(k.ty(), v)
        } else {
            v
        },
    )
}
