use super::{
    field_type, hierarchy::component, signature, Check, Cp, Frame, Method, Type, THROWABLE,
};
use crate::classfile::bytecode::Instruction;
use Type::*;

const NUMBERS: [Type; 4] = [Int, Long, Float, Double];

impl Method<'_> {
    fn constant(&self, index: u16) -> Check<&Cp> {
        self.types
            .class
            .constant_pool
            .get(index as usize)
            .ok_or("Invalid constant pool index")
    }

    fn text(&self, index: u16) -> Check<&str> {
        match self.constant(index)? {
            Cp::Utf8(s) => Ok(s),
            _ => Err("Expected UTF8 constant"),
        }
    }

    fn member(&self, index: u16) -> Check<(&str, &str)> {
        let Cp::NameAndType(name, desc) = self.constant(index)? else {
            return Err("Expected name and type");
        };
        Ok((self.text(*name)?, self.text(*desc)?))
    }

    fn ldc(&self, index: u16, wide: bool) -> Check<Type> {
        let t = match self.constant(index)? {
            Cp::Integer(_) => Int,
            Cp::Float(_) => Float,
            Cp::Long(_) => Long,
            Cp::Double(_) => Double,
            Cp::String(i) => {
                self.text(*i)?;
                Type::reference("java/lang/String")
            }
            Cp::Class(_) => {
                self.class_name(index)?;
                Type::reference("java/lang/Class")
            }
            Cp::MethodHandle(..) => Type::reference("java/lang/invoke/MethodHandle"),
            Cp::MethodType(_) => Type::reference("java/lang/invoke/MethodType"),
            _ => return Err("Illegal constant for ldc"),
        };
        if (t.width() == 2) != wide {
            return Err("Wrong constant width for ldc");
        }
        Ok(t)
    }

    fn field(&self, op: u8, index: u16, f: &mut Frame) -> Check<()> {
        let Cp::Fieldref(owner, id) = self.constant(index)? else {
            return Err("Expected field reference");
        };
        let owner = self.class_name(*owner)?;
        let (name, desc) = self.member(*id)?;
        let (ty, rest) = field_type(desc)?;
        if !rest.is_empty() {
            return Err("Invalid field descriptor");
        }
        if op == 0xb3 || op == 0xb5 {
            f.expect(&ty, self.types)?;
        }
        if op == 0xb4 || op == 0xb5 {
            let obj = f.pop()?;
            // 构造方法在调用 super 前可以写入本类声明的字段（如内部类 this$0）。
            if obj == This
                && op == 0xb5
                && owner == self.types.class.class_name
                && self
                    .types
                    .class
                    .field_info
                    .values()
                    .any(|v| v.field_name == name && v.descriptor == desc)
            {
                return Ok(());
            }
            if !obj.fits(&Type::reference(owner), self.types) {
                return Err("Wrong field receiver type");
            }
        }
        if op == 0xb2 || op == 0xb4 {
            f.push(ty);
        }
        Ok(())
    }

    fn invoke(&self, ins: &Instruction, f: &mut Frame) -> Check<()> {
        let (owner, id) = match (ins.op, self.constant(ins.arg as u16)?) {
            (0xb6..=0xb8, Cp::Methodref(owner, id)) | (0xb9, Cp::InterfaceMethodref(owner, id)) => {
                (self.class_name(*owner)?, *id)
            }
            (0xb7 | 0xb8, Cp::InterfaceMethodref(owner, id))
                if self.types.class.major_version >= 52 =>
            {
                (self.class_name(*owner)?, *id)
            }
            (0xba, Cp::InvokeDynamic(_, id)) => ("", *id),
            _ => return Err("Wrong method reference kind"),
        };
        let (name, desc) = self.member(id)?;
        let (args, result) = signature(desc)?;
        if ins.op == 0xb9
            && args.iter().map(Type::width).sum::<usize>() + 1
                != self.code.body.code[ins.pc + 3] as usize
        {
            return Err("Invalid invokeinterface argument count");
        }
        for t in args.iter().rev() {
            f.expect(t, self.types)?;
        }
        if name == "<init>" {
            if ins.op != 0xb7 || result.is_some() {
                return Err("Invalid constructor invocation");
            }
            let receiver = f.pop()?;
            let class = self.types.class;
            let initialized = match receiver {
                This if owner == class.class_name || owner == class.super_class_name => {
                    &class.class_name
                }
                New(pc) => {
                    let offset = pc as usize + 1;
                    let code = &self.code.body.code;
                    let allocated =
                        self.class_name(u16::from_be_bytes([code[offset], code[offset + 1]]))?;
                    if allocated != owner && !(class.serialization_accessor && desc == "()V") {
                        return Err("Constructor does not match new");
                    }
                    allocated
                }
                _ => return Err("Constructor requires an uninitialized object"),
            };
            f.initialize(&receiver, Type::reference(initialized));
        } else {
            if name.starts_with('<') {
                return Err("Illegal call to initializer");
            }
            if !matches!(ins.op, 0xb8 | 0xba) {
                f.expect(&Type::reference(owner), self.types)?;
            }
        }
        if let Some(t) = result {
            f.push(t);
        }
        Ok(())
    }

    fn array(&self, kind: u8, store: bool, f: &mut Frame) -> Check<()> {
        let ty = match kind {
            1 => Long,
            2 => Float,
            3 => Double,
            _ => Int,
        };
        if store {
            if kind == 4 {
                f.reference()?;
            } else {
                f.expect(&ty, self.types)?;
            }
        }
        f.expect(&Int, self.types)?;
        let array = f.reference()?;
        let value = match array {
            Null if kind == 4 => Null,
            Null => ty,
            Ref(name) if kind == 4 => {
                Type::reference(component(&name).ok_or("Expected reference array")?)
            }
            Ref(name)
                if matches!(
                    (kind, &*name),
                    (0, "[I")
                        | (1, "[J")
                        | (2, "[F")
                        | (3, "[D")
                        | (5, "[B" | "[Z")
                        | (6, "[C")
                        | (7, "[S")
                ) =>
            {
                ty
            }
            _ => return Err("Wrong array type"),
        };
        if !store {
            f.push(value);
        }
        Ok(())
    }

    fn return_value(&self, op: u8, f: &mut Frame) -> Check<()> {
        match (op, &self.result) {
            (0xb1, None) => {}
            (0xac, Some(t @ Int))
            | (0xad, Some(t @ Long))
            | (0xae, Some(t @ Float))
            | (0xaf, Some(t @ Double))
            | (0xb0, Some(t @ Ref(_))) => f.expect(t, self.types)?,
            _ => return Err("Wrong return instruction for method descriptor"),
        }
        if f.pending_this {
            return Err("Constructor returns before initialization");
        }
        Ok(())
    }

    pub(super) fn step(&self, ins: &Instruction, f: &mut Frame) -> Check<()> {
        let op = ins.op;
        let index = ins.arg as u16;
        let max = self.code.max_locals;
        let types = self.types;
        match op {
            0x00 | 0xa7 | 0xc8 => {}
            0x01 => f.push(Null),
            0x02..=0x08 | 0x10 | 0x11 => f.push(Int),
            0x09 | 0x0a => f.push(Long),
            0x0b..=0x0d => f.push(Float),
            0x0e | 0x0f => f.push(Double),
            0x12..=0x14 => f.push(self.ldc(index, op == 0x14)?),
            0x15..=0x19 => f.local(index as usize, op - 0x15, false, max)?,
            0x1a..=0x2d => f.local(((op - 0x1a) % 4) as usize, (op - 0x1a) / 4, false, max)?,
            0x2e..=0x35 => self.array(op - 0x2e, false, f)?,
            0x36..=0x3a => f.local(index as usize, op - 0x36, true, max)?,
            0x3b..=0x4e => f.local(((op - 0x3b) % 4) as usize, (op - 0x3b) / 4, true, max)?,
            0x4f..=0x56 => self.array(op - 0x4f, true, f)?,
            0x57..=0x5f => f.rearrange(op)?,
            0x60..=0x77 => {
                let t = &NUMBERS[(op % 4) as usize];
                f.expect(t, types)?;
                if op < 0x74 {
                    f.expect(t, types)?;
                }
                f.push(t.clone());
            }
            0x78..=0x83 => {
                let t = if op.is_multiple_of(2) { Int } else { Long };
                f.expect(if op < 0x7e { &Int } else { &t }, types)?;
                f.expect(&t, types)?;
                f.push(t);
            }
            0x84 => {
                if f.locals.get((ins.arg as u32 >> 16) as usize) != Some(&Int) {
                    return Err("iinc requires an int local");
                }
            }
            0x85..=0x93 => {
                let (from, to) = match op {
                    0x85 => (Int, Long),
                    0x86 => (Int, Float),
                    0x87 => (Int, Double),
                    0x88 => (Long, Int),
                    0x89 => (Long, Float),
                    0x8a => (Long, Double),
                    0x8b => (Float, Int),
                    0x8c => (Float, Long),
                    0x8d => (Float, Double),
                    0x8e => (Double, Int),
                    0x8f => (Double, Long),
                    0x90 => (Double, Float),
                    _ => (Int, Int),
                };
                f.expect(&from, types)?;
                f.push(to);
            }
            0x94..=0x98 => {
                let t = match op {
                    0x94 => Long,
                    0x95 | 0x96 => Float,
                    _ => Double,
                };
                f.expect(&t, types)?;
                f.expect(&t, types)?;
                f.push(Int);
            }
            0x99..=0x9e | 0xaa | 0xab => f.expect(&Int, types)?,
            0x9f..=0xa4 => {
                f.expect(&Int, types)?;
                f.expect(&Int, types)?;
            }
            0xa5 | 0xa6 => {
                f.pop_identity()?;
                f.pop_identity()?;
            }
            0xac..=0xb1 => self.return_value(op, f)?,
            0xb2..=0xb5 => self.field(op, index, f)?,
            0xb6..=0xba => self.invoke(ins, f)?,
            0xbb => {
                if self.class_name(index)?.starts_with('[') {
                    return Err("new requires a non-array class");
                }
                let value = New(ins.pc as u16);
                if f.stack.contains(&value) {
                    return Err("Repeated uninitialized object");
                }
                f.initialize(&value, Top);
                f.push(value);
            }
            0xbc => {
                f.expect(&Int, types)?;
                f.push(Type::reference(match index {
                    4 => "[Z",
                    5 => "[C",
                    6 => "[F",
                    7 => "[D",
                    8 => "[B",
                    9 => "[S",
                    10 => "[I",
                    11 => "[J",
                    _ => return Err("Invalid newarray type"),
                }));
            }
            0xbd => {
                f.expect(&Int, types)?;
                let name = self.class_name(index)?;
                if name.starts_with('[') {
                    if name.len() - name.trim_start_matches('[').len() >= 255 {
                        return Err("Too many array dimensions");
                    }
                    f.push(Ref(format!("[{name}").into()));
                } else {
                    f.push(Ref(format!("[L{name};").into()));
                }
            }
            0xbe => {
                if let Ref(name) = f.reference()? {
                    if !name.starts_with('[') {
                        return Err("arraylength requires an array");
                    }
                }
                f.push(Int);
            }
            0xbf => f.expect(&Type::reference(THROWABLE), types)?,
            0xc0 | 0xc1 => {
                f.reference()?;
                let name = self.class_name(index)?;
                f.push(if op == 0xc0 {
                    Type::reference(name)
                } else {
                    Int
                });
            }
            0xc2 | 0xc3 | 0xc6 | 0xc7 => {
                f.pop_identity()?;
            }
            0xc5 => {
                let name = self.class_name(index)?;
                let dims = self.code.body.code[ins.pc + 3] as usize;
                if dims == 0 || dims > name.len() - name.trim_start_matches('[').len() {
                    return Err("Invalid multianewarray dimensions");
                }
                for _ in 0..dims {
                    f.expect(&Int, types)?;
                }
                f.push(Type::reference(name));
            }
            _ => return Err("Unsupported bytecode"),
        }
        Ok(())
    }
}
