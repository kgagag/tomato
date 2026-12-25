//! 跟踪循环前新建的一个小对象。字段写入同时更新堆和寄存器，
//! 在对象逃逸之前，读取相同对象的字段可以直接用寄存器。
use super::*;
use crate::classfile::class::FieldAccessFlag as Flag;
use cranelift_frontend::Variable;

#[derive(Default)]
pub(super) struct Scalars {
    // 第一个跳转目标之后的 new 可能反复执行，暂不跟踪。
    pub closed: bool,
    active: Option<(usize, Variable)>, // 类编号和保存对象编号的寄存器，0 表示失效
    fields: Vec<(u32, Variable)>,      // 字段偏移和保存字段值的寄存器
}

impl Scalars {
    pub fn start(&mut self, f: &mut FunctionBuilder, class: &Class, id: Value) {
        // 限制寄存器数量。只处理本类直接声明的 int 和引用，不跨继承层次推断别名。
        if self.closed
            || self.active.is_some()
            || class.super_class_name != "java/lang/Object"
            || class.instance_size > 6 * 4
        {
            return;
        }
        for field in class.field_info.values() {
            if !Flag::Static.is_set(field.access_flag)
                && !Flag::Volatile.is_set(field.access_flag)
                && matches!(
                    field.descriptor.as_bytes().first(),
                    Some(b'I' | b'L' | b'[')
                )
            {
                self.fields.push((field.offset, f.declare_var(I32)));
            }
        }
        if !self.fields.is_empty() {
            let key = f.declare_var(I32);
            self.active = Some((class.id, key));
            f.def_var(key, id);
        }
    }

    // 每个机器码入口都从未跟踪状态开始，只有执行了 new 才启用。新对象的字段初值为零。
    pub fn initialize(&self, f: &mut FunctionBuilder) {
        self.forget(f);
        for &(_, var) in &self.fields {
            let zero = f.ins().iconst(I32, 0);
            f.def_var(var, zero);
        }
    }

    pub fn forget(&self, f: &mut FunctionBuilder) {
        if let Some((_, key)) = self.active {
            let zero = f.ins().iconst(I32, 0);
            f.def_var(key, zero);
        }
    }

    // 存入其他对象或数组时，只有被存进去的引用恰好是这个对象才会使跟踪失效。
    pub fn publish(&self, f: &mut FunctionBuilder, value: Value) {
        if let Some((_, key)) = self.active {
            let id = f.use_var(key);
            let same = f.ins().icmp(IntCC::Equal, id, value);
            let zero = f.ins().iconst(I32, 0);
            let next = f.ins().select(same, zero, id);
            f.def_var(key, next);
        }
    }

    // 调用方已经做过非空和类型检查，同一类的其他实例仍须从堆读。
    pub fn field(
        &self,
        f: &mut FunctionBuilder,
        owner: usize,
        id: Value,
        offset: u32,
    ) -> Option<(Value, Variable)> {
        let (class, key) = self.active?;
        if owner != class {
            return None;
        }
        let &(_, var) = self.fields.iter().find(|(off, _)| *off == offset)?;
        let tracked = f.use_var(key);
        Some((f.ins().icmp(IntCC::Equal, tracked, id), var))
    }
}
