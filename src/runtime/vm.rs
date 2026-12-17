use std::sync::{Arc, Mutex};

use crate::{
    common::{error::Throwable, stack_frame::StackFrame},
    interpreter::instructions::op_code::op_code::do_opcode,
    runtime::{heap::Heap, metaspace::Metaspace},
};

// 启动时独占 Vm，执行 Java 代码时各线程共享同一个堆和元空间。
pub struct Vm {
    pub heap: Heap,
    pub metaspace: Metaspace,
}

pub type SharedRuntime = Arc<Mutex<Vm>>;

impl Vm {
    pub fn create() -> Vm {
        Self::with_limit(super::heap::DEFAULT_HEAP_SIZE)
    }

    pub fn with_limit(limit: usize) -> Self {
        let metaspace = Metaspace::create();
        let mut heap = Heap::with_limit(limit);
        heap.roots.world = Arc::clone(&metaspace.world);
        Self { heap, metaspace }
    }

    pub fn into_shared(self) -> SharedRuntime {
        let threads = Arc::clone(&self.metaspace.threads);
        let runtime = Arc::new(Mutex::new(self));
        threads.attach(&runtime);
        runtime
    }
}

pub struct JavaThread {
    pub runtime: SharedRuntime,
    stack: Vec<StackFrame>,
    object_id: u32,
    world: Arc<crate::memory::gc::World>,
}

impl JavaThread {
    pub fn new(runtime: SharedRuntime, object_id: u32) -> Self {
        let world = runtime.lock().unwrap().heap.roots.world.clone();
        Self {
            runtime,
            world,
            stack: Vec::new(),
            object_id,
        }
    }

    pub fn run(&mut self, mut entry: StackFrame) -> Result<(), Throwable> {
        entry.thread_object = self.object_id;
        self.stack.push(entry);
        let result = do_opcode(&mut self.stack, &self.runtime, &self.world.gate);
        // 异常分发本身失败时也不保留旧帧，避免报告异常时恢复已终止的入口。
        self.stack.clear();
        result
    }
}
