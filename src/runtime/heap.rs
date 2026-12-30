//! Heap 是线程自己的分配器和临时根。所有线程通过 SharedHeap 访问同一块对象内存。
mod address;
mod allocation;
mod array;
mod arraycopy;
mod barrier;
mod field;
mod jit;
mod layout;
mod mirror;
mod string;
mod sweep;
#[cfg(test)]
mod tests;
pub(crate) use layout::*;
mod bytes;
mod compact;
mod primitive;
mod regions;
use crate::{
    classfile::class::{Class, FieldAccessFlag},
    classloader::loader::Loader,
    common::{
        error::{Exception, JvmError, Throwable},
        param::DataType,
        stack_frame::StackFrame,
    },
    memory::{
        bitmap::Bitmap,
        free_list::{FreeList, Segments, SPLIT},
        gc::{Collector, Concurrent, GcFields, ReferenceKind, Roots},
    },
    runtime::{classes::Classes, metaspace::Metaspace},
};
pub(crate) use compact::Forwarding;
pub use regions::MAX_HEAP;
use regions::{decode, encode, Starts};
#[cfg(test)]
pub(crate) const PAGE_SIZE: usize = 4096;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering, Ordering::*},
        Arc, Mutex, RwLock,
    },
};

pub const DEFAULT_HEAP_SIZE: usize = 4 * 1024 * 1024;

// 解释器和机器码共用游标。Full GC 会使旧分配区失效。
#[derive(Default)]
pub(crate) struct Tlab {
    pub(crate) epoch: usize,
    pub(crate) cursor: usize,
    pub(crate) end: usize,
}

#[derive(Default)]
struct Pool {
    used: usize,
    free_after_gc: usize,
    high_water: usize,
    blocks: FreeList,
    waiting: Vec<AllocationRequest>,
}

// 在分配池锁内给已经在等空间的线程预留一块，避免刚释放的空间被别的线程抢光。
struct AllocationRequest {
    thread: std::thread::ThreadId,
    bytes: usize,
    reserved: bool,
}

impl Pool {
    fn new(limit: usize) -> Self {
        let mut pool = Self::default();
        pool.blocks.release(0, limit & !7);
        pool
    }
    fn grant_waiters(&mut self, limit: usize) {
        for request in &mut self.waiting {
            if request.reserved {
                continue;
            }
            if limit - self.used >= request.bytes {
                self.used += request.bytes;
                request.reserved = true;
            }
        }
    }
}

pub struct Heap {
    pub(crate) shared: Arc<SharedHeap>,
    pub(crate) roots: Roots,
    pub(crate) local: Tlab,
    pub trace_gc: bool,
}

// 只在同一次无安全点的堆扫描中使用。字段位置按 32 位槽计数。
pub(crate) struct FieldReader<'a> {
    heap: &'a Heap,
    tag: u32,
    size: usize,
    a: usize,
    b: usize,
}

impl<'a> FieldReader<'a> {
    // 实验：仅从已验证的 Node[] 引用槽和同类型的 next 链接进入。
    #[inline(always)]
    pub(crate) fn node(&self, id: u32) -> (u32, &'a AtomicU32) {
        let start = decode(id);
        debug_assert!(self.heap.contiguous(id));
        debug_assert_eq!(self.heap.header_at(start), self.tag);
        // SAFETY: 仅用于连续的普通节点，已在分配新表之前排除树化和分段。
        let words = unsafe { self.heap.narrow_words(start, self.size) };
        (words[self.a].load(Relaxed), &words[self.b])
    }

    #[cfg(test)]
    #[inline(always)]
    pub(crate) fn read(&self, id: u32) -> Option<(u32, u32)> {
        if !self.heap.is_published(id)
            || (self.heap.split_count.load(Acquire) != 0 && self.heap.split.contains(id as usize))
        {
            return None;
        }
        let start = decode(id);
        if self.heap.header_at(start) != self.tag {
            return None;
        }
        // SAFETY: 已确认是该类的连续实例，整个实例没有 long/double 槽。读取期间无安全点。
        let words = unsafe { self.heap.narrow_words(start, self.size) };
        Some((words[self.a].load(Relaxed), words[self.b].load(Relaxed)))
    }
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
    // 一个 8 字节单元只允许一种原子宽度。对象生存期间不改变。
    wide: Bitmap,
    // 分段只发生在并发模式下，另存一位，不占用引用的任何位。
    split: Bitmap,
    pub(crate) split_count: AtomicU32,
    starts: Starts,
    array_types: Mutex<Vec<(Option<u32>, u8, u8)>>,
    hashes: [Mutex<HashMap<u32, i32>>; 16],
    next_hash: AtomicU32,
    segments: RwLock<HashMap<usize, Segments>>,
    limit: usize,
    pool: Mutex<Pool>,
    pub(crate) fields: Mutex<HashMap<u32, GcFields>>,
    str_pool: Mutex<HashMap<Vec<u16>, u32>>,
    pub(crate) class_pool: Mutex<HashMap<Loader, HashMap<Arc<str>, u32>>>,
    // Class 镜像是常驻 GC 根，反射查询可直接按对象引用取内部类名。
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
    pending_entry: usize,
    reservation: bool,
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
            pending_entry: 0,
            reservation: false,
        }
    }

    pub(crate) fn jit_alloc<'a>(&'a mut self, space: &'a Metaspace) -> Allocator<'a> {
        Allocator {
            allow_gc: false,
            ..self.alloc(&[], space)
        }
    }

    // 只有移动对象的收集才会使 TLAB 失效。与 Allocator::reserve 共用这个版本号。
    #[inline]
    pub(crate) fn tlab_epoch(&self) -> usize {
        if self.concurrent().is_some() {
            0
        } else {
            self.collection_count()
        }
    }

    #[inline]
    pub(crate) fn register_new(&self, first: u32, stride: u32, count: u32) {
        if let Some(gc) = self.concurrent() {
            gc.marker.allocated(first, stride, count);
        }
    }

    // 分配区已清零。提交者负责在发布起始位前登记对象。
    #[inline]
    fn try_local(&mut self, bytes: usize) -> Option<usize> {
        if self.local.epoch != self.tlab_epoch() {
            return None;
        }
        let local = &mut self.local;
        if local.end - local.cursor < bytes {
            return None;
        }
        let start = local.cursor;
        local.cursor += bytes;
        Some(start)
    }

    pub(crate) fn jit_instance(&mut self, space: &Metaspace, class: usize) -> Option<u32> {
        let layout = &space.classes[class];
        if layout.wide_offsets.is_empty() {
            if let Some(start) = self.try_local(instance_bytes(layout) as usize) {
                let id = encode(start);
                self.word32(start)
                    .store(class_bits(layout.id as u32), Relaxed);
                self.register_new(id, 0, 1);
                self.starts.publish(id);
                if self.roots.depth != 0 {
                    self.roots.temporary.push(id);
                }
                return Some(id);
            }
        }
        self.jit_alloc(space).object(class).ok().map(|id| id as u32)
    }

    fn standalone(&mut self) -> Allocator<'_> {
        Allocator {
            heap: self,
            stack: &[],
            classes: None,
            allow_gc: true,
            full: false,
            pending_entry: 0,
            reservation: false,
        }
    }

    pub fn create() -> Heap {
        Self::with_limit(DEFAULT_HEAP_SIZE)
    }

    pub fn with_limit(limit: usize) -> Self {
        assert!(limit <= MAX_HEAP, "Heap exceeds compressed reference range");
        let limit = limit.min(u32::MAX as usize * 8);
        Self {
            shared: Arc::new(SharedHeap {
                memory: words(limit.div_ceil(8)),
                wide: Bitmap::new(limit.div_ceil(8)),
                starts: Starts::new(limit),
                split: Bitmap::new(limit / 8 + 1),
                limit,
                pool: Mutex::new(Pool::new(limit)),
                ..Default::default()
            }),
            roots: Roots::default(),
            local: Tlab::default(),
            trace_gc: false,
        }
    }

    // 在启动任何 Java 线程、分配第一个对象之前选择收集器。
    pub fn enable_concurrent_gc(&mut self) -> std::io::Result<()> {
        let world = &self.roots.world;
        let pool = self.pool.lock().unwrap();
        if pool.high_water != 0
            || Arc::strong_count(&self.shared) != 1
            || world.concurrent.get().is_some()
        {
            return Err(std::io::Error::other(
                "GC mode must be set once before startup",
            ));
        }
        let gc = Concurrent::start(self)?;
        world.threads.marker.set(gc.marker.clone()).unwrap();
        world.concurrent.set(gc).unwrap();

        Ok(())
    }

    #[inline]
    pub(crate) fn concurrent(&self) -> Option<&Concurrent> {
        self.roots.world.concurrent.get()
    }

    pub(crate) fn protect(&self, id: u32) {
        if let Some(gc) = self.concurrent() {
            gc.marker.protect(id);
        }
    }

    pub(crate) fn store_static(
        &self,
        slot: &mut crate::common::value::StackFrameValue,
        value: crate::common::value::StackFrameValue,
    ) {
        use crate::common::value::StackFrameValue::Reference;
        if let Reference(id) = *slot {
            self.protect(id);
        }
        if let Reference(id) = value {
            self.protect(id);
        }
        *slot = value;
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

    // 压缩引用从 1 开始。基址只用于寻址，不直接解引用。
    pub(crate) fn jit_reference_base(&self) -> *const AtomicU64 {
        self.memory.as_ptr().wrapping_sub(1)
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
        self.pool.lock().unwrap().high_water / 8 + 1
    }

    pub(crate) fn reference_limit(&self) -> usize {
        self.limit / 8 + 1
    }
    pub(crate) fn is_published(&self, id: u32) -> bool {
        self.starts.contains(id)
    }
    pub(crate) fn contiguous(&self, id: u32) -> bool {
        self.is_published(id) && !self.split.contains(id as usize)
    }
    pub(crate) fn jit_starts(&self) -> *const AtomicU64 {
        self.starts.words.as_ptr()
    }
    pub(crate) fn identity_hash(&self, id: u32) -> i32 {
        if id == 0 {
            return 0;
        }
        *self.hashes[id as usize % self.hashes.len()]
            .lock()
            .unwrap()
            .entry(id)
            .or_insert_with(|| {
                self.next_hash
                    .fetch_add(0x9e3779b9, Relaxed)
                    .wrapping_add(1) as i32
            })
    }

    pub(crate) fn register_class(&self, class: &Class) {
        if let (Some(gc), Some(offset)) = (self.concurrent(), class.declared_referent()) {
            gc.marker.referent.set(offset).ok();
        }
        if let Some(id) = class.protection_domain {
            self.protect(id);
        }
        if let Loader::User(id) = class.loader {
            self.protect(id);
        }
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
            "java/lang/ref/FinalReference" => ReferenceKind::Final,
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
        layout.bytes = instance_bytes(class);
        fields.insert(class.id as u32, layout);
    }

    pub(crate) fn has_reservation(&self) -> bool {
        let thread = std::thread::current().id();
        self.pool
            .lock()
            .unwrap()
            .waiting
            .iter()
            .any(|w| w.thread == thread && w.reserved)
    }

    fn release_tlab(&mut self) {
        if self.concurrent().is_some() && self.local.cursor < self.local.end {
            let mut pool = self.shared.pool.lock().unwrap();
            let tail = self.local.end - self.local.cursor;
            pool.blocks.release(self.local.cursor, tail);
            pool.used -= tail;
            self.local.cursor = self.local.end;
        }
    }

    #[cfg(test)]
    pub(crate) fn live_ids(&self) -> Vec<u32> {
        self.starts.iter(self.id_limit()).collect()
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

impl Drop for Heap {
    fn drop(&mut self) {
        self.release_tlab();
    }
}

impl Heap {
    pub fn put_reference_array_element(&self, id: u32, index: usize, value: u64) {
        self.store_reference(
            self.word32(self.at(id, ARRAY_HEADER_SIZE as usize + index * 4)),
            value as u32,
        );
    }
    pub fn get_reference_array_element(&self, id: u32, index: usize) -> Option<u64> {
        let v = self.read(self.at(id, ARRAY_HEADER_SIZE as usize + index * 4), 4);
        (v != 0).then_some(v)
    }
    pub fn put_array_element(&self, id: u32, index: usize, value: u64) {
        self.array_view(id).expect("array").put(index, value)
    }
    pub fn get_array_element(&self, id: u32, index: usize) -> (u8, Option<u64>) {
        let array = self.array_view(id).expect("array");
        (array.kind, array.get(index))
    }
}
// 只在当前指令内借用，不能跨越可能移动对象的分配和安全点。
pub(crate) struct ArrayView<'a> {
    heap: &'a Heap,
    key: usize,
    pub id: u32,
    pub len: u32,
    pub kind: u8,
}

impl ArrayView<'_> {
    #[inline]
    fn element(&self, index: usize) -> (usize, usize) {
        assert!(index < self.len as usize);
        let width = if self.kind == 12 {
            4
        } else {
            primitive_width(self.kind) as usize
        };
        (
            self.heap
                .position(self.key, ARRAY_HEADER_SIZE as usize + index * width),
            width,
        )
    }
    #[inline]
    pub(crate) fn get(&self, index: usize) -> Option<u64> {
        let (pos, width) = self.element(index);
        let bits = self.heap.read(pos, width);
        (self.kind != 12 || bits != 0).then_some(bits)
    }
    #[inline]
    pub(crate) fn put(&self, index: usize, bits: u64) {
        let (pos, width) = self.element(index);
        if self.kind == 12 {
            self.heap
                .store_reference(self.heap.word32(pos), bits as u32);
        } else {
            self.heap.write(pos, width, bits);
        }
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
        (index < self.len).then(|| {
            self.heap
                .read(self.heap.position(self.start, 8 + 2 * index), 2) as u16
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = u16> + '_ {
        (0..self.len).map(|i| self.heap.read(self.heap.position(self.start, 8 + 2 * i), 2) as u16)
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
mod access_tests;

#[cfg(test)]
mod atomic_bench;
