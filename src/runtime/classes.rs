//! 类发布后不移动。线程只共享定义，调用点的解析缓存和类型反馈由各线程自己维护。
use crate::classfile::class::{Class, Resolution};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex, OnceLock,
};

const PAGE: usize = 256;
type Page = Box<[OnceLock<Class>]>;

#[derive(Debug)]
struct Table {
    pages: Box<[OnceLock<Page>]>,
    len: AtomicUsize,
    publish: Mutex<()>,
}

#[derive(Debug)]
pub struct Classes {
    table: Arc<Table>,
    caches: Vec<Option<Box<Resolution>>>,
    pub(crate) intrinsic_stats: bool,
    pub(crate) branches: Option<crate::jit::profile::Branches>,
}

impl Default for Classes {
    fn default() -> Self {
        Self {
            table: Arc::new(Table {
                pages: (0..4096).map(|_| OnceLock::new()).collect(),
                len: AtomicUsize::new(0),
                publish: Mutex::new(()),
            }),
            caches: Vec::new(),
            intrinsic_stats: false,
            branches: None,
        }
    }
}

impl Classes {
    pub(crate) fn share(&self) -> Self {
        Self {
            table: self.table.clone(),
            intrinsic_stats: self.intrinsic_stats,
            caches: Vec::new(),
            branches: None,
        }
    }

    pub fn len(&self) -> usize {
        self.table.len.load(Ordering::Acquire)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, i: usize) -> Option<&Class> {
        self.table.pages.get(i / PAGE)?.get()?[i % PAGE].get()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Class> {
        (0..self.len()).map(|i| &self[i])
    }

    // 仅在发布已经完成解析的定义时持锁。加载父类和执行 Java 代码在锁外进行。
    pub fn push(&mut self, class: Class) {
        let _guard = self.table.publish.lock().unwrap();
        let i = self.len();
        let page =
            self.table.pages[i / PAGE].get_or_init(|| (0..PAGE).map(|_| OnceLock::new()).collect());
        page[i % PAGE].set(class).unwrap();
        self.table.len.store(i + 1, Ordering::Release);
    }

    pub(crate) fn cache_mut(&mut self, id: usize) -> &mut Resolution {
        if id >= self.caches.len() {
            self.caches.resize_with(id + 1, Default::default);
        }
        self.caches[id].get_or_insert_with(Default::default)
    }

    pub(crate) fn cache(&self, id: usize) -> &Resolution {
        static EMPTY: OnceLock<Resolution> = OnceLock::new();
        self.caches
            .get(id)
            .and_then(Option::as_deref)
            .unwrap_or_else(|| EMPTY.get_or_init(Resolution::default))
    }
}

impl std::ops::Index<usize> for Classes {
    type Output = Class;
    fn index(&self, i: usize) -> &Class {
        self.get(i).expect("unknown class id")
    }
}

// 只用于构造尚未共享的测试类。
impl std::ops::IndexMut<usize> for Classes {
    fn index_mut(&mut self, i: usize) -> &mut Class {
        let table = Arc::get_mut(&mut self.table).expect("class already published");
        table.pages[i / PAGE].get_mut().unwrap()[i % PAGE]
            .get_mut()
            .unwrap()
    }
}
