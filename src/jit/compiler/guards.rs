//! 每个循环检查点只记住最近一次通过检查的对象。退出机器码后记录随栈帧丢弃。
use super::*;
use crate::jit::runtime::Runtime;
use cranelift_frontend::Variable;
use std::{collections::HashSet, mem::offset_of};

#[derive(Default)]
pub(super) struct Guards {
    pub stable: HashSet<Value>,
    pub versions: Vec<Value>,
    sites: Vec<(Variable, Variable)>,
}

pub(super) struct Site {
    id: Variable,
    data: Variable,
    pass: Block,
}

impl Guards {
    // 普通入口、OSR 和解释器返回都经过这里。GC 后不能沿用上次的堆偏移。
    pub fn initialize(&self, f: &mut FunctionBuilder) {
        for &(id, data) in &self.sites {
            let zero = f.ins().iconst(I32, 0);
            f.def_var(id, zero);
            let zero = f.ins().iconst(I64, 0);
            f.def_var(data, zero);
        }
    }

    pub fn descriptor(
        &mut self,
        f: &mut FunctionBuilder,
        id: Value,
        table: Value,
    ) -> Option<(Site, Value)> {
        if !self.eligible(id) {
            return None;
        }
        // 与解释器一致，其他线程定义新类后重新检查接口继承关系。
        let ptr = f.ins().load(
            I64,
            MemFlagsData::new(),
            table,
            offset_of!(Runtime, definitions) as i32,
        );
        let version = f.ins().atomic_load(I64, MemFlagsData::new(), ptr);
        self.versions.push(version);
        Some((self.begin(f, id, Some(version)), version))
    }

    pub fn offset(&mut self, f: &mut FunctionBuilder, id: Value) -> Option<Site> {
        self.eligible(id).then(|| self.begin(f, id, None))
    }

    fn eligible(&self, id: Value) -> bool {
        // 只为循环中稳定的引用生成，限制大方法的寄存器压力。
        self.sites.len() < 8 && self.stable.contains(&id)
    }

    fn begin(&mut self, f: &mut FunctionBuilder, id: Value, version: Option<Value>) -> Site {
        let saved = f.declare_var(I32);
        let data = f.declare_var(I64);
        self.sites.push((saved, data));
        let last = f.use_var(saved);
        let same = f.ins().icmp(IntCC::Equal, id, last);
        let hit = if let Some(version) = version {
            let previous = f.use_var(data);
            let valid = f.ins().icmp(IntCC::Equal, version, previous);
            f.ins().band(same, valid)
        } else {
            let non_null = f.ins().icmp_imm(IntCC::NotEqual, id, 0);
            f.ins().band(same, non_null)
        };
        let pass = f.create_block();
        let check = f.create_block();
        f.ins().brif(hit, pass, &[], check, &[]);
        f.switch_to_block(check);
        Site {
            id: saved,
            data,
            pass,
        }
    }
}

impl Site {
    pub fn remember(self, f: &mut FunctionBuilder, id: Value, data: Value) -> Value {
        f.def_var(self.id, id);
        f.def_var(self.data, data);
        f.ins().jump(self.pass, &[]);
        f.switch_to_block(self.pass);
        f.use_var(self.data)
    }
}
