//! Heap 是线程自己的分配器和临时根。所有线程通过 SharedHeap 访问同一块对象内存。
use crate::{
    classfile::class::{Class, FieldAccessFlag},
    classloader::loader::Loader,
    common::{
        error::{JvmError, Throwable},
        param::DataType,
        stack_frame::StackFrame,
    },
    memory::gc::{Collector, GcFields, ReferenceKind, Roots},
    runtime::{classes::Classes, metaspace::Metaspace},
};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*},
        Arc, Mutex,
    },
};

pub const DEFAULT_HEAP_SIZE: usize = 4 * 1024 * 1024;
// 头部低 32 位保存标记、维度和元素类型，高 32 位是类编号或长度。
// 引用数组再用 4 字节保存元素类编号。所有对象起点均按 8 字节对齐。
pub(crate) const OBJECT_HEADER_SIZE: u32 = 8;
pub(crate) const ARRAY_HEADER_SIZE_BASIC: u32 = 8;
pub(crate) const ARRAY_HEADER_SIZE_REFERENCE: u32 = 12;
// 类编号从 0 开始。只有分配时元素类还未加载的数组才按名称查找。
pub(crate) const UNRESOLVED_COMPONENT: u32 = u32::MAX;
// 标记位定义
pub(crate) const OBJECT_FLAG: u8 = 0b10000000;
//引用类型数组
pub(crate) const REFERENCE_ARRAY_FLAG: u8 = 0b01100000;
//基本类型多维数组
pub(crate) const REFERENCE_ARRAY_MULTI_FLAG: u8 = 0b01000000;

fn primitive_width(atype: u8) -> u32 {
    match atype {
        4 | 8 => 1,  // boolean, byte
        5 | 9 => 2,  // char, short
        6 | 10 => 4, // float, int
        7 | 11 => 8, // double, long
        _ => unreachable!("Invalid primitive array type"),
    }
}

#[derive(Default)]
struct Tlab {
    epoch: usize,
    cursor: usize,
    end: usize,
    ids: Vec<u32>,
}

#[derive(Default)]
struct Pool {
    used: usize,
    free_after_gc: usize,
    highest: usize,
    free: Vec<u32>,
}

pub struct Heap {
    pub(crate) shared: Arc<SharedHeap>,
    pub(crate) roots: Roots,
    local: Tlab,
    pub trace_gc: bool,
}

impl std::ops::Deref for Heap {
    type Target = SharedHeap;
    fn deref(&self) -> &SharedHeap {
        &self.shared
    }
}

#[derive(Default)]
pub struct SharedHeap {
    memory: Box<[AtomicU64]>,
    // 一个 8 字节单元只允许一种原子宽度。分配时写入，直到 STW 回收才会改变。
    wide: Box<[AtomicBool]>,
    // 每项低 32 位为偏移，高 32 位为对象实际字节数。零表示空闲。
    pub(crate) address_map: Box<[AtomicU64]>,
    limit: usize,
    pool: Mutex<Pool>,
    pub(crate) fields: Mutex<HashMap<u32, GcFields>>,
    str_pool: Mutex<HashMap<Vec<u16>, u32>>,
    pub(crate) class_pool: Mutex<HashMap<Loader, HashMap<Arc<str>, u32>>>,
    // Class 镜像是常驻 GC 根，反射查询可直接按对象编号取内部类名。
    mirror_names: Mutex<HashMap<u32, (Loader, Arc<str>)>>,
    collector: Mutex<Option<Collector>>,
    pub(crate) collections: AtomicUsize,
    // 仅记录分配数组时尚无 class ID 的引用类型，避免丢失数组元素类型。
    pub(crate) unresolved_components: Mutex<HashMap<u32, String>>,
    // 按 FileDescriptor 对象 ID 共享文件位置。堆释放时一并关闭未显式关闭的文件。
    // UnixNativeDispatcher.open 返回整数，构造 FileDescriptor 之前即可使用。
    pub(crate) nio_files: Mutex<HashMap<i32, std::fs::File>>,
    pub(crate) nio_dirs: Mutex<HashMap<i64, std::fs::ReadDir>>,
    pub(crate) files: Mutex<HashMap<u32, std::fs::File>>,
    pub(crate) archives: Mutex<HashMap<u32, crate::native::native_zipfile::Archive>>,
    pub(crate) zip_streams: Mutex<HashMap<u32, crate::native::native_zip::Stream>>,
    // Unsafe 的堆外地址只在当前 VM 的缓冲区内有效，不能访问宿主指针。
    pub(crate) buffers: Mutex<std::collections::BTreeMap<u32, Vec<u8>>>,
    pub(crate) sockets: Mutex<HashMap<u32, socket2::Socket>>,
    #[cfg(unix)]
    pub(crate) channels: Mutex<crate::native::native_channel::Channels>,
}

pub(crate) struct Allocator<'a> {
    heap: &'a mut Heap,
    stack: &'a [StackFrame],
    classes: Option<&'a Classes>,
    allow_gc: bool,
    full: bool,
}

fn words(count: usize) -> Box<[AtomicU64]> {
    // SAFETY: 全零是合法的 AtomicU64。一次性预留虚拟地址，未使用的页由系统按需分配。
    unsafe { Box::<[AtomicU64]>::new_zeroed_slice(count).assume_init() }
}

impl Heap {
    pub(crate) fn alloc<'a>(
        &'a mut self,
        stack: &'a [StackFrame],
        space: &'a Metaspace,
    ) -> Allocator<'a> {
        Allocator {
            heap: self,
            stack,
            classes: Some(&space.classes),
            allow_gc: true,
            full: false,
        }
    }

    pub(crate) fn jit_alloc<'a>(&'a mut self, space: &'a Metaspace) -> Allocator<'a> {
        Allocator {
            allow_gc: false,
            ..self.alloc(&[], space)
        }
    }

    fn standalone(&mut self) -> Allocator<'_> {
        Allocator {
            heap: self,
            stack: &[],
            classes: None,
            allow_gc: true,
            full: false,
        }
    }

    pub fn create() -> Heap {
        Self::with_limit(DEFAULT_HEAP_SIZE)
    }

    pub fn with_limit(limit: usize) -> Self {
        assert!(limit <= u32::MAX as usize, "Heap address exceeds 32 bits");
        Self {
            shared: Arc::new(SharedHeap {
                memory: words(limit.div_ceil(8)),
                // SAFETY: 全零即 AtomicBool(false)，默认使用两个 32 位单元。
                wide: unsafe {
                    Box::<[AtomicBool]>::new_zeroed_slice(limit.div_ceil(8)).assume_init()
                },
                address_map: words(limit / 8 + 1),
                limit,
                ..Default::default()
            }),
            roots: Roots::default(),
            local: Tlab::default(),
            trace_gc: false,
        }
    }

    pub(crate) fn attach(
        shared: Arc<SharedHeap>,
        world: Arc<crate::memory::gc::World>,
        trace_gc: bool,
    ) -> Self {
        let mut roots = Roots::default();
        roots.world = world;
        Self {
            shared,
            roots,
            local: Tlab::default(),
            trace_gc,
        }
    }

    pub(crate) fn fork(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            roots: self.roots.fork(),
            local: Tlab::default(),
            trace_gc: self.trace_gc,
        }
    }

    pub(crate) fn jit_memory(&self) -> *const AtomicU64 {
        self.memory.as_ptr()
    }
    pub fn capacity(&self) -> usize {
        self.limit
    }
    pub fn free_bytes(&self) -> usize {
        self.limit - self.pool.lock().unwrap().used
    }
    pub fn collection_count(&self) -> usize {
        self.collections.load(Acquire)
    }
    pub(crate) fn id_limit(&self) -> usize {
        self.pool.lock().unwrap().highest + 1
    }

    pub(crate) fn register_class(&self, class: &Class) {
        let mut fields = self.fields.lock().unwrap();
        let mut layout = if class.super_class_name.is_empty() {
            GcFields::default()
        } else {
            fields
                .get(&(class.super_class_id as u32))
                .cloned()
                .unwrap_or_default()
        };
        // 子类继承引用语义，例如 sun.misc.Cleaner 也是 PhantomReference。
        layout.kind = match class.class_name.as_str() {
            "java/lang/ref/WeakReference" => ReferenceKind::Weak,
            "java/lang/ref/SoftReference" => ReferenceKind::Soft,
            "java/lang/ref/PhantomReference" => ReferenceKind::Phantom,
            _ => layout.kind,
        };
        for field in class.field_info.values() {
            if !FieldAccessFlag::Static.is_set(field.access_flag)
                && matches!(
                    field.data_type,
                    DataType::Reference(_) | DataType::Array { .. }
                )
            {
                layout.offsets.push(field.offset);
            }
        }
        fields.insert(class.id as u32, layout);
    }

    // STW 期间按物理地址向前移动。TLAB 的尾部空隙不属于任何对象。
    pub(crate) fn compact(&self, marked: &[bool]) {
        let mut pool = self.pool.lock().unwrap();
        let mut live = Vec::new();
        pool.free.clear();
        for (id, &keep) in marked.iter().enumerate().take(pool.highest + 1).skip(1) {
            let entry = &self.address_map[id];
            if keep {
                let word = entry.load(Relaxed);
                live.push((word as u32 as usize, id, (word >> 32) as usize));
            } else {
                entry.store(0, Relaxed);
                pool.free.push(id as u32);
            }
        }
        live.sort_unstable_by_key(|v| v.0);
        let mut dest = 0;
        for (start, id, size) in live {
            if start != dest {
                // 只有 GC 可以在所有工作线程暂停后统一按 64 位搬运。
                for i in 0..size / 8 {
                    let src = start / 8 + i;
                    let dst = dest / 8 + i;
                    self.memory[dst].store(self.memory[src].load(Relaxed), Relaxed);
                    self.wide[dst].store(self.wide[src].load(Relaxed), Relaxed);
                }
                self.address_map[id].store((size as u64) << 32 | dest as u64, Relaxed);
            }
            dest += size;
        }
        for word in &self.memory[dest / 8..pool.used / 8] {
            word.store(0, Relaxed);
        }
        for flag in &self.wide[dest / 8..pool.used / 8] {
            flag.store(false, Relaxed);
        }
        pool.used = dest;
        pool.free_after_gc = self.limit - dest;
        self.str_pool
            .lock()
            .unwrap()
            .retain(|_, id| marked[*id as usize]);
        self.unresolved_components
            .lock()
            .unwrap()
            .retain(|&id, _| marked[id as usize]);
        self.files
            .lock()
            .unwrap()
            .retain(|&id, _| marked[id as usize]);
        self.archives
            .lock()
            .unwrap()
            .retain(|&id, _| marked[id as usize]);
        self.zip_streams
            .lock()
            .unwrap()
            .retain(|&id, _| marked[id as usize]);
        self.sockets
            .lock()
            .unwrap()
            .retain(|&id, _| marked[id as usize]);
        #[cfg(unix)]
        self.channels.lock().unwrap().collect(marked);
        self.collections.fetch_add(1, Release);
    }

    #[cfg(test)]
    pub(crate) fn live_ids(&self) -> Vec<u32> {
        (1..self.id_limit())
            .filter(|&i| self.address_map[i].load(Relaxed) != 0)
            .map(|i| i as u32)
            .collect()
    }

    pub fn create_object(&mut self, class: &Class) -> Result<usize, Throwable> {
        self.standalone().create_object(class)
    }

    pub fn create_basic_array(
        &mut self,
        atype: u8,
        len: u32,
        dimension: u8,
    ) -> Result<usize, Throwable> {
        self.standalone().basic_array(atype, len, dimension)
    }

    pub fn create_reference_array(
        &mut self,
        class_id: u32,
        len: u32,
        dimension: u8,
        atype: u8,
    ) -> Result<usize, Throwable> {
        self.standalone()
            .reference_array(class_id, len, dimension, atype)
    }

    pub fn clone_instance(&mut self, id: u32, class: &Class) -> Result<usize, Throwable> {
        self.standalone().clone_instance(id, class)
    }
}

impl Allocator<'_> {
    pub(crate) fn collect(&mut self) -> Result<(), Throwable> {
        self.full_gc(None)
    }

    // None 表示显式 GC，Some 表示堆已满或有分配在等待空间。
    fn full_gc(&mut self, allocation: Option<usize>) -> Result<(), Throwable> {
        let heap = self.heap.fork();
        let epoch = heap.collection_count();
        let shared = heap.shared.clone();
        let classes = self.classes.map(Classes::share);
        self.heap.roots.pause(self.stack, || {
            let mut worker = shared.collector.lock().unwrap();
            // 其他线程已完成一轮 GC 时复用结果。但若它只执行了 System.gc()，
            // 保留的软引用仍可能挡住这次分配，必须按内存压力再收一次。
            if heap.collection_count() == epoch
                || allocation.is_some_and(|bytes| heap.free_bytes() < bytes)
            {
                if worker.is_none() {
                    *worker = Some(Collector::start().map_err(|e| {
                        JvmError::out_of_memory(
                            heap.capacity() as u64,
                            0,
                            format!("Cannot start GC: {e}"),
                        )
                    })?);
                }
                worker
                    .as_ref()
                    .unwrap()
                    .collect(heap, classes, allocation.is_some());
            }
            Ok(())
        })
    }

    // 小对象在本线程的分配区内递增指针。只有补充空间或编号时才访问共享池。
    fn reserve(&mut self, bytes: usize) -> Option<usize> {
        let heap = &mut self.heap;
        let shared = &heap.shared;
        let local = &mut heap.local;
        let epoch = shared.collections.load(Acquire);
        if local.epoch != epoch {
            *local = Tlab {
                epoch,
                ..Default::default()
            };
        }
        let mut start = local.cursor;
        if local.ids.is_empty() || local.end - start < bytes {
            let mut pool = shared.pool.lock().unwrap();
            let limit = shared.limit;
            let chunk = (limit / 128).clamp(8, 16384) & !7;
            if local.ids.is_empty() {
                let batch = (chunk / 8).min(64);
                for _ in 0..batch {
                    if let Some(id) = pool.free.pop() {
                        local.ids.push(id);
                    } else if pool.highest < limit / 8 {
                        pool.highest += 1;
                        local.ids.push(pool.highest as u32);
                    } else {
                        break;
                    }
                }
                local.ids.reverse();
                if local.ids.is_empty() {
                    return None;
                }
            }
            if local.end - start < bytes {
                let free = limit - pool.used;
                if bytes > free || !self.allow_gc && bytes == free {
                    return None;
                }
                start = pool.used;
                // 大对象单独分配，不丢弃当前分配区剩余空间。接近上限时按需分配。
                if bytes > chunk / 2 || free <= chunk * 2 {
                    pool.used += bytes;
                    self.full = pool.used == limit;
                } else {
                    pool.used += chunk;
                    local.cursor = start + bytes;
                    local.end = pool.used;
                }
            } else {
                local.cursor += bytes;
            }
        } else {
            local.cursor += bytes;
        }
        let id = local.ids.pop().unwrap() as usize;
        shared.address_map[id].store((bytes as u64) << 32 | start as u64, Release);
        Some(id)
    }

    fn malloc(&mut self, size: u32) -> Result<usize, Throwable> {
        let bytes = size as usize;
        if let Some(id) = self.reserve(bytes) {
            return Ok(id);
        }
        while self.allow_gc && bytes <= self.heap.capacity() {
            self.full_gc(Some(bytes))?;
            if let Some(id) = self.reserve(bytes) {
                return Ok(id);
            }
            // GC 后空间够，但本线程恢复前被别的线程用完了。只有压缩完
            // 仍放不下时，才能确定这次分配确实超出了堆上限。
            if self.heap.pool.lock().unwrap().free_after_gc < bytes {
                break;
            }
        }
        Err(
            JvmError::out_of_memory(self.heap.capacity() as u64, bytes as u64, "Java heap space")
                .into(),
        )
    }

    fn allocated(&mut self, id: usize, header: u64) -> Result<usize, Throwable> {
        let start = self.heap.address(id);
        self.heap.wide[start / 8].store(true, Relaxed);
        self.heap.memory[start / 8].store(header, Release);
        if self.heap.roots.depth != 0 || self.full {
            self.heap.roots.temporary.push(id as u32);
        }
        if self.full {
            self.full = false;
            let result = self.full_gc(Some(0));
            if self.heap.roots.depth == 0 {
                self.heap.roots.temporary.pop();
            }
            result?;
        }
        Ok(id)
    }

    pub(crate) fn object(&mut self, class_id: usize) -> Result<usize, Throwable> {
        self.create_object(&self.classes.unwrap()[class_id])
    }

    fn create_object(&mut self, class: &Class) -> Result<usize, Throwable> {
        if self.classes.is_none() {
            self.heap.register_class(class);
        }
        let size = (OBJECT_HEADER_SIZE + class.instance_size).next_multiple_of(8);
        let id = self.malloc(size)?;
        for &offset in &class.wide_offsets {
            self.heap.wide[(self.heap.address(id) + 8 + offset as usize) / 8].store(true, Relaxed);
        }
        self.allocated(id, (class.id as u64) << 32 | OBJECT_FLAG as u64)
    }

    pub(crate) fn clone_instance(&mut self, id: u32, class: &Class) -> Result<usize, Throwable> {
        let copy = self.create_object(class)?;
        let from = self.heap.address(id as usize) + 8;
        let to = self.heap.address(copy) + 8;
        let mut i = 0;
        while i < class.instance_size as usize {
            let width = if self.heap.wide[(from + i) / 8].load(Relaxed) {
                8
            } else {
                4
            };
            let bits = self.heap.read(from + i, width);
            self.heap.write(to + i, width, bits);
            i += width;
        }
        Ok(copy)
    }
    fn allocate_array(&mut self, header: u32, len: u32, width: u32) -> Result<usize, Throwable> {
        // 先在 u64 中算出包含对象头和对齐填充的字节数，防止大数组回绕成小分配。
        let bytes = u64::from(header) + u64::from(len) * u64::from(width);
        let aligned = (bytes + 7) & !7;
        let size = u32::try_from(aligned).map_err(|_| {
            JvmError::out_of_memory(
                self.heap.capacity() as u64,
                aligned,
                "Requested array size exceeds VM limit",
            )
        })?;
        self.malloc(size)
    }

    pub(crate) fn basic_array(
        &mut self,
        atype: u8,
        len: u32,
        dimension: u8,
    ) -> Result<usize, Throwable> {
        let size = primitive_width(atype);
        let id = self.allocate_array(ARRAY_HEADER_SIZE_BASIC, len, size)?;
        if size == 8 {
            let first = self.heap.address(id) / 8 + 1;
            for flag in &self.heap.wide[first..first + len as usize] {
                flag.store(true, Relaxed);
            }
        }
        self.allocated(
            id,
            (len as u64) << 32 | (atype as u64) << 16 | (dimension as u64) << 8,
        )
    }

    pub(crate) fn reference_array(
        &mut self,
        class_id: u32,
        len: u32,
        dimension: u8,
        atype: u8,
    ) -> Result<usize, Throwable> {
        let id = self.allocate_array(ARRAY_HEADER_SIZE_REFERENCE, len, 4)?;
        let flag = if atype == 12 {
            REFERENCE_ARRAY_FLAG
        } else {
            REFERENCE_ARRAY_MULTI_FLAG
        };
        self.heap
            .write(self.heap.address(id) + 8, 4, class_id as u64);
        self.allocated(
            id,
            (len as u64) << 32 | (atype as u64) << 16 | (dimension as u64) << 8 | flag as u64,
        )
    }
}

impl Heap {
    #[inline]
    pub(crate) fn address(&self, id: usize) -> usize {
        self.address_map[id].load(Acquire) as u32 as usize
    }

    // 数据布局在对象发布前确定。两种原子访问绝不同时覆盖同一段内存。
    #[inline]
    fn word32(&self, pos: usize) -> &AtomicU32 {
        assert!(!self.wide[pos / 8].load(Relaxed));
        let base = self.memory[pos / 8].as_ptr().cast::<u32>();
        // SAFETY: base 按 8 字节对齐，选择其中一个 4 字节单元。上面的宽度检查
        // 排除了对象头、long 和 double。GC 只在所有工作线程停下后改变布局。
        unsafe { AtomicU32::from_ptr(base.add((pos / 4) & 1)) }
    }
    #[inline]
    fn word64(&self, pos: usize) -> &AtomicU64 {
        assert!(pos.is_multiple_of(8) && self.wide[pos / 8].load(Relaxed));
        &self.memory[pos / 8]
    }

    #[inline]
    fn read(&self, pos: usize, width: usize) -> u64 {
        if width == 8 {
            return self.word64(pos).load(SeqCst);
        }
        let word = self.word32(pos).load(SeqCst);
        ((word >> ((pos & 3) * 8)) & (u32::MAX >> (32 - width * 8))) as u64
    }

    #[inline]
    fn write(&self, pos: usize, width: usize, value: u64) {
        if width == 8 {
            self.word64(pos).store(value, SeqCst);
        } else if width == 4 {
            self.word32(pos).store(value as u32, SeqCst);
        } else {
            let shift = (pos & 3) * 8;
            let mask = (u32::MAX >> (32 - width * 8)) << shift;
            let _ = self.word32(pos).fetch_update(SeqCst, SeqCst, |old| {
                Some((old & !mask) | (((value as u32) << shift) & mask))
            });
        }
    }

    pub(crate) fn compare_exchange(
        &self,
        id: u32,
        offset: usize,
        width: usize,
        old: u64,
        new: u64,
    ) -> bool {
        let pos = self.address(id as usize) + offset;
        if width == 8 {
            self.word64(pos)
                .compare_exchange(old, new, SeqCst, SeqCst)
                .is_ok()
        } else {
            self.word32(pos)
                .compare_exchange(old as u32, new as u32, SeqCst, SeqCst)
                .is_ok()
        }
    }

    #[inline]
    fn header(&self, id: u32) -> u64 {
        self.word64(self.address(id as usize)).load(Acquire)
    }

    // 对象头的高 32 位在数组中是长度，只有普通对象才返回类编号。
    #[inline]
    pub(crate) fn instance_class(&self, id: u32) -> Option<u32> {
        let header = self.header(id);
        (header as u8 == OBJECT_FLAG).then_some((header >> 32) as u32)
    }

    pub fn is_array(&self, id: usize) -> bool {
        self.header(id as u32) as u8 != OBJECT_FLAG
    }
    pub fn get_class(&self, id: u32) -> u32 {
        (self.header(id) >> 32) as u32
    }
    pub fn get_object_class_id(&self, id: usize) -> Result<u32, Throwable> {
        Ok(self.get_class(id as u32))
    }
    pub fn get_array_length(&self, id: u32) -> u32 {
        (self.header(id) >> 32) as u32
    }
    pub fn get_array_info(&self, id: u32) -> (Option<u32>, u8, u8) {
        let header = self.header(id);
        let class = (header as u8 == REFERENCE_ARRAY_FLAG)
            .then(|| self.read(self.address(id as usize) + 8, 4) as u32);
        (class, (header >> 16) as u8, (header >> 8) as u8)
    }

    pub(crate) fn unresolved_component(&self, id: u32) -> Result<String, Throwable> {
        self.unresolved_components
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or_else(|| JvmError::class_format("array", "Missing component type", None).into())
    }

    pub fn put_basic_array_element(&self, id: u32, index: usize, value: u64) {
        let width = primitive_width((self.header(id) >> 16) as u8) as usize;
        self.write(self.address(id as usize) + 8 + index * width, width, value);
    }
    pub fn get_basic_array_element(&self, id: u32, index: usize) -> (u8, Option<u64>) {
        let kind = (self.header(id) >> 16) as u8;
        let width = primitive_width(kind) as usize;
        (
            kind,
            Some(self.read(self.address(id as usize) + 8 + index * width, width)),
        )
    }
    pub fn put_reference_array_element(&self, id: u32, index: usize, value: u64) {
        self.write(self.address(id as usize) + 12 + index * 4, 4, value);
    }
    pub fn get_reference_array_element(&self, id: u32, index: usize) -> Option<u64> {
        let v = self.read(self.address(id as usize) + 12 + index * 4, 4);
        (v != 0).then_some(v)
    }
    pub fn put_array_element(&self, id: u32, index: usize, value: u64) {
        if self.header(id) as u8 == 0 {
            self.put_basic_array_element(id, index, value);
        } else {
            self.put_reference_array_element(id, index, value);
        }
    }
    pub fn get_array_element(&self, id: u32, index: usize) -> (u8, Option<u64>) {
        if self.header(id) as u8 == 0 {
            self.get_basic_array_element(id, index)
        } else {
            (12, self.get_reference_array_element(id, index))
        }
    }

    // 只对整个有效载荷都按 32 位访问的数组建立视图，排除对象头和引用数组的类编号。
    fn array_words32(&self, id: u32) -> &[AtomicU32] {
        let entry = self.address_map[id as usize].load(Acquire);
        let start = entry as u32 as usize / 8;
        let size = (entry >> 32) as usize / 8;
        let words = &self.memory[start + 1..start + size];
        let header = self.memory[start].load(Acquire);
        let skip = match header as u8 {
            0 if primitive_width((header >> 16) as u8) <= 4 => 0,
            REFERENCE_ARRAY_FLAG | REFERENCE_ARRAY_MULTI_FLAG => 1,
            _ => unreachable!("Expected a narrow array"),
        };
        // SAFETY: 分配时已固定为 32 位原子单元，范围来自实际分配大小，起点按 8 字节对齐。
        // 复制期间没有 GC 安全点，两端都用共享原子引用，允许同一数组重叠。
        let data = unsafe {
            std::slice::from_raw_parts(words.as_ptr().cast::<AtomicU32>(), words.len() * 2)
        };
        &data[skip..]
    }

    // 调用者已确认类型和范围。只有同一数组向右重叠时才需要倒序复制。
    pub(crate) fn copy_array(
        &self,
        src: u32,
        src_pos: usize,
        dst: u32,
        dst_pos: usize,
        len: usize,
    ) {
        if len == 0 || (src == dst && src_pos == dst_pos) {
            return;
        }
        let reverse = src == dst && src_pos < dst_pos && dst_pos < src_pos + len;
        let header = self.header(src);
        let refs = header as u8 != 0;
        let width = if refs {
            4
        } else {
            primitive_width((header >> 16) as u8) as usize
        };
        let from = src_pos * width;
        let to = dst_pos * width;
        let bytes = len * width;
        // 只合并两端对齐的完整字。零散的 byte/char 仍用原来的 CAS 保留相邻元素。
        if width <= 4 && from.is_multiple_of(4) && to.is_multiple_of(4) && bytes.is_multiple_of(4) {
            let source = &self.array_words32(src)[from / 4..(from + bytes) / 4];
            let target = &self.array_words32(dst)[to / 4..(to + bytes) / 4];
            let pairs = source.iter().zip(target);
            let copy = |(a, b): (&AtomicU32, &AtomicU32)| {
                if refs {
                    b.store(a.load(Acquire), Release);
                } else {
                    b.store(a.load(Relaxed), Relaxed);
                }
            };
            if reverse {
                pairs.rev().for_each(copy);
            } else {
                pairs.for_each(copy);
            }
            return;
        }
        if width == 8 {
            let a = self.address(src as usize) / 8 + 1 + src_pos;
            let b = self.address(dst as usize) / 8 + 1 + dst_pos;
            let source = &self.memory[a..a + len];
            let target = &self.memory[b..b + len];
            for i in 0..len {
                let n = if reverse { len - i - 1 } else { i };
                target[n].store(source[n].load(Relaxed), Relaxed);
            }
            return;
        }
        let from = self.address(src as usize) + 8 + from;
        let to = self.address(dst as usize) + 8 + to;
        for i in 0..len {
            let n = if reverse { len - i - 1 } else { i };
            self.write(to + n * width, width, self.read(from + n * width, width));
        }
    }

    pub(crate) fn char_array(&self, id: u32) -> Option<Chars<'_>> {
        if !self.is_array(id as usize) || self.get_array_info(id) != (None, 5, 1) {
            return None;
        }
        Some(Chars {
            heap: self,
            start: self.address(id as usize) + 8,
            len: self.get_array_length(id) as usize,
        })
    }

    pub fn get_field_ptr(&self, id: u32, offset: u32) -> Option<u32> {
        let value = self.get_field_i32(id, offset) as u32;
        (value != 0).then_some(value)
    }
    pub fn get_field_i8(&self, id: u32, offset: u32) -> i8 {
        self.read(self.address(id as usize) + 8 + offset as usize, 1) as i8
    }
    pub fn put_field_i8(&self, id: u32, offset: u32, value: i8) {
        self.write(
            self.address(id as usize) + 8 + offset as usize,
            1,
            value as u64,
        );
    }
    pub fn get_field_i16(&self, id: u32, offset: u32) -> i16 {
        self.read(self.address(id as usize) + 8 + offset as usize, 2) as i16
    }
    pub fn put_field_i16(&self, id: u32, offset: u32, value: i16) {
        self.write(
            self.address(id as usize) + 8 + offset as usize,
            2,
            value as u64,
        );
    }
    pub fn get_field_i32(&self, id: u32, offset: u32) -> i32 {
        self.read(self.address(id as usize) + 8 + offset as usize, 4) as i32
    }
    pub fn put_field_i32(&self, id: u32, offset: u32, value: i32) {
        self.write(
            self.address(id as usize) + 8 + offset as usize,
            4,
            value as u64,
        );
    }
    pub fn get_field_i64(&self, id: u32, offset: u32) -> i64 {
        self.read(self.address(id as usize) + 8 + offset as usize, 8) as i64
    }
    pub fn put_field_i64(&self, id: u32, offset: u32, value: i64) {
        self.write(
            self.address(id as usize) + 8 + offset as usize,
            8,
            value as u64,
        );
    }
    pub fn get_field_f32(&self, id: u32, offset: u32) -> f32 {
        f32::from_bits(self.read(self.address(id as usize) + 8 + offset as usize, 4) as _)
    }
    pub fn put_field_f32(&self, id: u32, offset: u32, value: f32) {
        self.write(
            self.address(id as usize) + 8 + offset as usize,
            4,
            value.to_bits() as u64,
        );
    }
    pub fn get_field_f64(&self, id: u32, offset: u32) -> f64 {
        f64::from_bits(self.read(self.address(id as usize) + 8 + offset as usize, 8) as _)
    }
    pub fn put_field_f64(&self, id: u32, offset: u32, value: f64) {
        self.write(
            self.address(id as usize) + 8 + offset as usize,
            8,
            value.to_bits(),
        );
    }
    pub fn put_field_reference(&self, id: u32, offset: u32, value: u32) {
        self.write(
            self.address(id as usize) + 8 + offset as usize,
            4,
            value as u64,
        );
    }
    pub fn put_field_u32(&self, id: u32, offset: u32, value: u32) {
        self.write(
            self.address(id as usize) + 8 + offset as usize,
            4,
            value as u64,
        );
    }

    pub fn get_constant_pool_class(&self, name: &str) -> Option<u32> {
        self.class_mirror(Loader::Bootstrap, name)
            .or_else(|| self.class_mirror(Loader::Application, name))
    }
    pub(crate) fn class_mirror(&self, loader: Loader, name: &str) -> Option<u32> {
        self.class_pool
            .lock()
            .unwrap()
            .get(&loader)?
            .get(name)
            .copied()
    }
    pub fn put_into_class_constant_pool(&self, name: String, id: u32) -> u32 {
        self.publish_mirror(Loader::Bootstrap, name, id)
    }
    pub(crate) fn publish_mirror(&self, loader: Loader, name: String, id: u32) -> u32 {
        let name: Arc<str> = name.into();
        *self
            .class_pool
            .lock()
            .unwrap()
            .entry(loader)
            .or_default()
            .entry(name.clone())
            .or_insert_with(|| {
                self.mirror_names.lock().unwrap().insert(id, (loader, name));
                id
            })
    }
    pub(crate) fn mirror_name(&self, id: u32) -> Option<Arc<str>> {
        self.mirror_names
            .lock()
            .unwrap()
            .get(&id)
            .map(|(_, name)| name.clone())
    }
    pub(crate) fn mirror_loader(&self, id: u32) -> Loader {
        self.mirror_names
            .lock()
            .unwrap()
            .get(&id)
            .map_or(Loader::Bootstrap, |(loader, _)| *loader)
    }
    pub fn get_constant_string_pool(&self, units: &[u16]) -> Option<u32> {
        self.str_pool.lock().unwrap().get(units).copied()
    }
    pub fn intern_string(&self, units: Vec<u16>, id: u32) -> u32 {
        *self.str_pool.lock().unwrap().entry(units).or_insert(id)
    }
}
// 只在当前指令内借用字符数组，不把可并发修改的数据暴露成普通字节切片。
#[derive(Clone, Copy)]
pub(crate) struct Chars<'a> {
    heap: &'a Heap,
    start: usize,
    pub len: usize,
}

impl Chars<'_> {
    pub fn get(self, index: usize) -> Option<u16> {
        (index < self.len).then(|| self.heap.read(self.start + 2 * index, 2) as u16)
    }

    pub fn iter(&self) -> impl Iterator<Item = u16> + '_ {
        (0..self.len).map(|i| self.heap.read(self.start + 2 * i, 2) as u16)
    }

    pub fn starts_at(self, offset: usize, pattern: Self) -> bool {
        offset <= self.len
            && pattern.len <= self.len - offset
            && pattern
                .iter()
                .enumerate()
                .all(|(i, unit)| self.get(offset + i) == Some(unit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_copy_matches_copy_within_for_every_primitive_layout() {
        const N: usize = 9;
        let mut heap = Heap::with_limit(4096);
        for atype in 4..=11 {
            let id = heap.create_basic_array(atype, N as u32, 1).unwrap() as u32;
            let mask = u64::MAX >> (64 - primitive_width(atype) * 8);
            let values: [u64; N] = std::array::from_fn(|i| {
                let n = i as u64;
                if atype == 4 {
                    n & 1
                } else {
                    (n * 0x0102_0304_0506_0708) & mask
                }
            });
            for len in 0..=N {
                for src in 0..=N - len {
                    for dst in 0..=N - len {
                        let mut expected = values;
                        expected.copy_within(src..src + len, dst);
                        for (i, value) in values.into_iter().enumerate() {
                            heap.put_basic_array_element(id, i, value);
                        }
                        heap.copy_array(id, src, id, dst, len);
                        let actual: [u64; N] =
                            std::array::from_fn(|i| heap.get_basic_array_element(id, i).1.unwrap());
                        assert_eq!(
                            expected, actual,
                            "type={atype} src={src} dst={dst} len={len}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn only_the_published_class_mirror_has_a_cached_name() {
        let heap = Heap::with_limit(256);
        assert_eq!(heap.put_into_class_constant_pool("A".into(), 1), 1);
        assert_eq!(heap.put_into_class_constant_pool("A".into(), 2), 1);
        assert_eq!(heap.mirror_name(1).as_deref(), Some("A"));
        assert!(heap.mirror_name(2).is_none());
        assert_eq!(heap.get_constant_pool_class("A"), Some(1));
    }

    #[test]
    fn string_view_only_accepts_one_dimensional_char_arrays() {
        let mut heap = Heap::with_limit(512);
        let id = heap.create_basic_array(5, 3, 1).unwrap() as u32;
        for (i, unit) in [0x4e2d, 0xd83c, 0xdf45].into_iter().enumerate() {
            heap.put_basic_array_element(id, i, unit);
        }
        let text = heap.char_array(id).unwrap();
        assert_eq!(text.iter().collect::<Vec<_>>(), [0x4e2d, 0xd83c, 0xdf45]);
        assert_eq!(text.get(3), None);
        let bytes = heap.create_basic_array(8, 3, 1).unwrap() as u32;
        let matrix = heap.create_reference_array(0, 1, 2, 5).unwrap() as u32;
        let object = heap.create_object(&Class::new()).unwrap() as u32;
        for other in [bytes, matrix, object] {
            assert!(heap.char_array(other).is_none());
        }
    }

    #[test]
    fn jit_allocation_returns_before_filling_the_heap() {
        let mut heap = Heap::with_limit(32);
        let space = Metaspace::create();
        let id = heap.jit_alloc(&space).basic_array(10, 2, 1).unwrap();
        assert_eq!(heap.free_bytes(), 16);
        for len in [2, 3, u32::MAX] {
            assert!(heap.jit_alloc(&space).basic_array(10, len, 1).is_err());
            assert_eq!(heap.collection_count(), 0);
            assert_eq!(heap.free_bytes(), 16);
            assert_eq!(heap.live_ids().len(), 1);
        }
        assert_eq!(heap.get_array_length(id as u32), 2);
    }

    #[test]
    fn compaction_removes_tlab_gaps_and_discards_cached_ids_on_all_threads() {
        let mut a = Heap::with_limit(256 * 1024);
        let mut b = a.fork();
        let first = a.create_basic_array(10, 2, 1).unwrap() as u32;
        let second = b.create_basic_array(11, 1, 1).unwrap() as u32;
        let third = a.create_basic_array(8, 3, 1).unwrap() as u32;
        assert!(a.address(third as usize) < a.address(second as usize));
        b.put_array_element(second, 0, u64::MAX);
        a.put_array_element(third, 1, 99);
        a.roots.temporary.extend([second, third]);
        a.standalone().collect().unwrap();
        assert_eq!(a.capacity() - a.free_bytes(), 32);
        assert_eq!(a.address(third as usize), 0);
        assert_eq!(b.address(second as usize), 16);
        let x = a.create_basic_array(10, 2, 1).unwrap() as u32;
        let y = b.create_basic_array(10, 2, 1).unwrap() as u32;
        assert_ne!(x, y);
        assert_ne!(first, second);
        assert_eq!(a.live_ids().len(), 4);
        assert_eq!(b.get_array_element(second, 0).1, Some(u64::MAX));
        assert_eq!(a.get_array_element(third, 1).1, Some(99));
        assert_eq!(a.get_array_element(y, 0).1, Some(0));
    }

    #[test]
    fn oversized_allocation_leaves_heap_usable() {
        let mut heap = Heap::create();
        for len in [DEFAULT_HEAP_SIZE as u32, 1 << 29, u32::MAX] {
            assert!(matches!(
                heap.create_basic_array(11, len, 1),
                Err(Throwable::Error(JvmError::OutOfMemoryError { .. }))
            ));
        }
        let id = heap.create_basic_array(11, 1, 1).unwrap();
        assert_eq!(heap.get_array_length(id as u32), 1);
    }
}
