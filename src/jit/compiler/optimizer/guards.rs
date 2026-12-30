//! 每个循环检查点只记住最近一次通过检查的对象。退出机器码后记录随栈帧丢弃。
use super::*;
use crate::jit::runtime::Runtime;

use std::{collections::HashSet, mem::offset_of};

#[derive(Default)]
pub(in crate::jit::compiler) struct Guards {
    pub stable: HashSet<Value>,
    pub versions: Vec<Value>,
    sites: Vec<(Variable, Variable)>,
    shared: HashMap<Check, (Variable, Variable)>,
}

// 同一种检查才可共享。字段允许子类，调用接收者要求精确匹配。
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(in crate::jit::compiler) enum Check {
    Field(usize),
    Receiver(u32),
}

pub(in crate::jit::compiler) struct Site {
    id: Variable,
    data: Variable,
    pass: Block,
}

impl Guards {
    // 普通入口、OSR 和解释器返回都经过这里。GC 后不能沿用上次的堆偏移。
    pub fn initialize(&self, f: &mut Function) {
        for &(id, data) in &self.sites {
            // 用 32 位对象编号之外的哨兵，命中时只需一次比较。
            let empty = f.iconst(I64, -1);
            f.def_var(id, empty);
            let zero = f.iconst(I64, 0);
            f.def_var(data, zero);
        }
    }

    pub fn descriptor(
        &mut self,
        f: &mut Function,
        id: Value,
        table: Value,
    ) -> Option<(Site, Value)> {
        if !self.eligible(id) {
            return None;
        }
        // 与解释器一致，其他线程定义新类后重新检查接口继承关系。
        let ptr = f.load(
            I64,
            Memory::Plain,
            table,
            offset_of!(Runtime, definitions) as i32,
        );
        let version = f.atomic_load(I64, ptr);
        self.versions.push(version);
        Some((self.begin(f, id, Some(version)), version))
    }

    pub fn shared(&mut self, f: &mut Function, id: Value, check: Check) -> Option<Site> {
        if !self.stable.contains(&id) {
            return None;
        }
        let vars = if let Some(&vars) = self.shared.get(&check) {
            vars
        } else {
            if !self.eligible(id) {
                return None;
            }
            let vars = self.allocate(f);
            self.shared.insert(check, vars);
            vars
        };
        Some(Site::open(f, id, None, vars))
    }

    pub fn offset(&mut self, f: &mut Function, id: Value) -> Option<Site> {
        self.eligible(id).then(|| self.begin(f, id, None))
    }

    // 数组本身已验证非空。只复用同一个数组、同一个值的成功存储检查。
    pub fn store(&mut self, f: &mut Function, array: Value, value: Value) -> Option<(Site, Value)> {
        if !self.eligible(array) || !self.stable.contains(&value) {
            return None;
        }
        let key = f.uextend(I64, value);
        Some((self.begin(f, array, Some(key)), key))
    }

    fn eligible(&self, id: Value) -> bool {
        // 只为循环中稳定的引用生成，限制大方法的寄存器压力。
        self.sites.len() < 8 && self.stable.contains(&id)
    }

    fn begin(&mut self, f: &mut Function, id: Value, version: Option<Value>) -> Site {
        let vars = self.allocate(f);
        Site::open(f, id, version, vars)
    }

    fn allocate(&mut self, f: &mut Function) -> (Variable, Variable) {
        let vars = (f.declare_var(I64), f.declare_var(I64));
        self.sites.push(vars);
        vars
    }
}

impl Site {
    fn open(
        f: &mut Function,
        id: Value,
        version: Option<Value>,
        (saved, data): (Variable, Variable),
    ) -> Self {
        let last = f.use_var(saved);
        let id = f.uextend(I64, id);
        let same = f.icmp(IntCC::Equal, id, last);
        let hit = if let Some(version) = version {
            let previous = f.use_var(data);
            let valid = f.icmp(IntCC::Equal, version, previous);
            f.band(same, valid)
        } else {
            same
        };
        let pass = f.create_block();
        let check = f.create_block();
        f.brif(hit, pass, &[], check, &[]);
        f.switch_to_block(check);
        Site {
            id: saved,
            data,
            pass,
        }
    }

    pub fn remember(self, f: &mut Function, id: Value, data: Value) -> Value {
        let id = f.uextend(I64, id);
        f.def_var(self.id, id);
        f.def_var(self.data, data);
        f.jump(self.pass, &[]);
        f.switch_to_block(self.pass);
        f.use_var(self.data)
    }
}
