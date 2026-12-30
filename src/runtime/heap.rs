//! Heap 是线程自己的分配器和临时根。所有线程通过 SharedHeap 访问同一块对象内存。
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
// 普通对象的高 28 位为类号，低 4 位为 0。数组另有一个 32 位长度。
// 一维数组直接编码基本类型或元素类。多维数组按 (类号、维数、元素类型) 共享布局。
pub(crate) const OBJECT_HEADER_SIZE: u32 = 4;
pub(crate) const ARRAY_HEADER_SIZE: u32 = 8;
pub(crate) const CLASS_SHIFT: u32 = 4;
pub(crate) const SHAPE_MASK: u32 = 15;
pub(crate) const UNRESOLVED_COMPONENT: u32 = u32::MAX;
const UNRESOLVED_TYPE: u32 = 13;
const MULTI: u32 = 14;

#[inline]
fn class_bits(id: u32) -> u32 {
    assert!(id <= u32::MAX >> CLASS_SHIFT);
    id << CLASS_SHIFT
}

#[inline]
fn is_reference_array(tag: u32) -> bool {
    tag & SHAPE_MASK >= 12
}

#[inline]
fn array_width(tag: u32) -> u32 {
    if is_reference_array(tag) {
        4
    } else {
        primitive_width(tag as u8)
    }
}

pub(crate) fn reference_array_tag(class_id: u32) -> u32 {
    if class_id == UNRESOLVED_COMPONENT {
        UNRESOLVED_TYPE
    } else {
        class_bits(class_id) | 12
    }
}

fn array_bytes(len: u32, width: u32) -> u64 {
    (u64::from(ARRAY_HEADER_SIZE) + u64::from(len) * u64::from(width)).next_multiple_of(8)
}

pub(crate) fn instance_bytes(class: &Class) -> u32 {
    (OBJECT_HEADER_SIZE + class.instance_size).next_multiple_of(8)
}

pub(crate) fn primitive_width(atype: u8) -> u32 {
    match atype {
        4 | 8 => 1,  // boolean, byte
        5 | 9 => 2,  // char, short
        6 | 10 => 4, // float, int
        7 | 11 => 8, // double, long
        _ => unreachable!("Invalid primitive array type"),
    }
}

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

    // 类的实例大小只记一次。数组大小由不会变化的类型和长度决定。
    fn allocation_bytes(&self, start: usize, tag: u32, fields: &HashMap<u32, GcFields>) -> usize {
        if tag & SHAPE_MASK == 0 {
            fields[&(tag >> CLASS_SHIFT)].bytes as usize
        } else {
            let len = self.word32(start + 4).load(Relaxed);
            array_bytes(len, array_width(tag)) as usize
        }
    }

    fn clean_handles(&self, live: impl Fn(u32) -> bool) {
        for shard in &self.hashes {
            shard.lock().unwrap().retain(|&id, _| live(id));
        }
        self.str_pool.lock().unwrap().retain(|_, id| live(*id));
        self.unresolved_components
            .lock()
            .unwrap()
            .retain(|&id, _| live(id));
        self.files.lock().unwrap().retain(|&id, _| live(id));
        self.archives.lock().unwrap().retain(|&id, _| live(id));
        self.zip_streams.lock().unwrap().retain(|&id, _| live(id));
        self.sockets.lock().unwrap().retain(|&id, _| live(id));
        #[cfg(unix)]
        self.channels.lock().unwrap().collect(live);
    }

    // 调用时已按总大小扣过账，其他线程不会挤占这份容量。
    // 每次只从共享池取一块，不在持锁时遍历所有空洞或构造整张段表。
    fn claim_reserved(&self, bytes: usize) -> usize {
        let take = |bytes| {
            let mut pool = self.pool.lock().unwrap();
            let (start, len) = pool.blocks.take_part(bytes);
            pool.high_water = pool.high_water.max(start + len);
            (start, len)
        };
        let (first, len) = take(bytes);
        self.starts.reserve(first, first);
        if len == bytes {
            return first;
        }
        let mut parts = Segments::default();
        parts.push(first, len);
        let mut remaining = bytes - len;
        while remaining > 0 {
            let (start, len) = take(remaining);
            parts.push(start, len);
            remaining -= len;
        }
        if self.trace_gc {
            eprintln!(
                "[Concurrent allocation] bytes={bytes}, segments={}",
                parts.blocks().count()
            );
        }
        let key = first | SPLIT;
        // 在发布起始位之前计数。计数为零时 JIT 可以省去逐对象查分段表。
        self.split_count.fetch_add(1, Release);
        self.split.insert(encode(first) as usize);
        self.segments.write().unwrap().insert(key, parts);
        key
    }

    fn release_batch(&self, retired: &mut Vec<(usize, usize)>) {
        let mut pool = self.pool.lock().unwrap();
        for (start, size) in retired.drain(..) {
            pool.blocks.release(start, size);
            pool.used -= size;
        }
        pool.grant_waiters(self.limit);
    }

    // 先清除以引用为键的弱表和宿主资源，再归还物理块，以免复用地址时串用旧状态。
    pub(crate) fn sweep(
        &self,
        end: usize,
        fields: &HashMap<u32, GcFields>,
        live: impl Fn(u32) -> bool,
    ) -> usize {
        self.clean_handles(&live);
        let mut freed = 0;
        let mut retired: Vec<(usize, usize)> = Vec::with_capacity(128);
        let mut pending = 0;
        // 同类实例的大小固定。数组长度仍逐个读取。
        let mut layout = None;
        for id in self.starts.iter(end) {
            if live(id) {
                continue;
            }
            let key = self.location(id);
            let tag = self.header_at(key);
            let size = match layout {
                Some((last, size)) if tag == last => size,
                _ => {
                    let size = self.allocation_bytes(key & !SPLIT, tag, fields);
                    if tag & SHAPE_MASK == 0 {
                        layout = Some((tag, size));
                    }
                    size
                }
            };
            self.starts.remove(id);
            if key & SPLIT != 0 {
                self.split.remove(id as usize);
                self.split_count.fetch_sub(1, Release);
            }
            let parts =
                (key & SPLIT != 0).then(|| self.segments.write().unwrap().remove(&key).unwrap());
            let single = (parts.is_none()).then_some((key, size));
            let blocks = single
                .into_iter()
                .chain(parts.iter().flat_map(Segments::blocks));

            for (start, len) in blocks {
                // 清零在分配池锁外完成，保留原来的原子访问宽度。
                for i in start / 8..(start + len) / 8 {
                    if self.wide.contains(i) {
                        self.memory[i].store(0, Relaxed);
                        self.wide.remove(i);
                    } else {
                        self.word32(i * 8).store(0, Relaxed);
                        self.word32(i * 8 + 4).store(0, Relaxed);
                    }
                }
                // 按物理地址清扫，先合并相邻空间，避免为每个小对象更新两棵空闲树。
                // 定期归还可用空间，让分配线程不必等待整段清扫完成。
                match retired.last_mut() {
                    Some((prev, bytes)) if *prev + *bytes == start => *bytes += len,
                    _ => retired.push((start, len)),
                }
                pending += len;
                if retired.len() == 128 || pending >= 64 * 1024 {
                    self.release_batch(&mut retired);
                    pending = 0;
                }
            }

            freed += size;
        }
        if !retired.is_empty() {
            self.release_batch(&mut retired);
        }
        self.collections.fetch_add(1, Release);
        freed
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
    // System.gc 在 Java 调用边界，可以直接改写发起线程的栈。分配中途则固定借出的根。
    pub(crate) fn collect_stack(
        &mut self,
        stack: &mut [StackFrame],
        space: &Metaspace,
    ) -> Result<(), Throwable> {
        if self.concurrent().is_some() {
            return self.alloc(stack, space).collect();
        }
        let request = self.full_request(Some(&space.classes), None);
        self.roots.pause_slots(stack, None, request).0
    }

    fn full_request(
        &self,
        classes: Option<&Classes>,
        allocation: Option<usize>,
    ) -> impl FnOnce() -> Result<(), Throwable> + use<> {
        let heap = self.fork();
        let epoch = heap.collection_count();
        let shared = heap.shared.clone();
        let classes = classes.map(Classes::share);
        move || {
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
        }
    }
}

impl Allocator<'_> {
    pub(crate) fn collect(&mut self) -> Result<(), Throwable> {
        self.collect_for(None)
    }

    // None 表示显式 GC，Some 表示堆已满或有分配在等待空间。
    fn collect_for(&mut self, allocation: Option<usize>) -> Result<(), Throwable> {
        if self.heap.concurrent().is_some() {
            self.heap.release_tlab();
            let heap = &self.heap;
            let classes = self.classes.map(Classes::share).unwrap_or_default();
            let thread = std::thread::current().id();
            if let Some(bytes) = allocation {
                let mut pool = heap.pool.lock().unwrap();
                pool.waiting.push(AllocationRequest {
                    thread,
                    bytes,
                    reserved: false,
                });
                pool.grant_waiters(heap.limit);
            }
            heap.roots.pause(self.stack, || {
                heap.concurrent()
                    .unwrap()
                    .wait(heap, &classes, allocation.is_some());
            });
            if allocation.is_some() {
                let mut pool = heap.pool.lock().unwrap();
                let index = pool
                    .waiting
                    .iter()
                    .position(|w| w.thread == thread)
                    .unwrap();
                self.reservation = pool.waiting.remove(index).reserved;
            }
            return Ok(());
        }
        let request = self.heap.full_request(self.classes, allocation);
        self.heap.roots.pause(self.stack, request)
    }

    // 已经计入 used 的预留区不再重复扣除容量。
    fn reserve(&mut self, bytes: usize) -> Option<usize> {
        let heap = &mut self.heap;
        if std::mem::take(&mut self.reservation) {
            self.pending_entry = heap.claim_reserved(bytes);
            return Some(encode(self.pending_entry & !SPLIT) as usize);
        }
        let epoch = heap.tlab_epoch();
        let shared = &heap.shared;
        let local = &mut heap.local;
        let gc = heap.roots.world.concurrent.get();
        if local.epoch != epoch {
            *local = Tlab {
                epoch,
                ..Default::default()
            };
        }
        if local.end - local.cursor >= bytes {
            self.pending_entry = local.cursor;
            local.cursor += bytes;
            return Some(encode(self.pending_entry) as usize);
        }
        let mut pool = shared.pool.lock().unwrap();
        let limit = shared.limit & !7;
        let chunk = (limit / 128).clamp(8, 16384) & !7;
        let tail = local.end - local.cursor;
        if tail != 0 {
            pool.blocks.release(local.cursor, tail);
            pool.used -= tail;
            local.cursor = local.end;
        }
        let free = limit - pool.used;
        if bytes > free || !self.allow_gc && bytes == free {
            return None;
        }
        let preferred = if bytes > chunk / 2 || free <= chunk * 2 {
            bytes
        } else {
            chunk
        };
        let block = pool.blocks.take(bytes, preferred.min(free));
        if let Some((pos, reserved)) = block {
            pool.used += reserved;
            pool.high_water = pool.high_water.max(pos + reserved);
            shared.starts.reserve(
                pos,
                if reserved == bytes {
                    pos
                } else {
                    pos + reserved - 8
                },
            );
            local.cursor = pos + bytes;
            local.end = pos + reserved;
            self.pending_entry = pos;
            self.full = gc.is_none() && pool.used == shared.limit;
        } else if gc.is_some() && self.allow_gc {
            // JIT 会复用刚分配的对象地址。没有连续空间时，在分配前回到解释器，
            // 由它处理分段分配。已有的分段对象仍按原规则访问。
            pool.used += bytes;
            drop(pool);
            self.pending_entry = heap.claim_reserved(bytes);
            return Some(encode(self.pending_entry & !SPLIT) as usize);
        } else {
            return None;
        }
        let used = pool.used;
        drop(pool);
        if let (Some(gc), Some(classes)) = (gc, self.classes) {
            gc.trigger(heap, classes, used);
        }
        Some(encode(self.pending_entry) as usize)
    }

    fn malloc(&mut self, bytes: usize) -> Result<usize, Throwable> {
        if let Some(id) = self.reserve(bytes) {
            return Ok(id);
        }
        while self.allow_gc && bytes <= self.heap.capacity() {
            self.collect_for(Some(bytes))?;
            if let Some(id) = self.reserve(bytes) {
                return Ok(id);
            }
            // 并发清扫按空闲总量给等待者预留空间，耗尽时不退回压缩。
            // Full GC 则要区分压缩后仍然不足和其他线程抢先分配。
            if self.heap.concurrent().is_some()
                || self.heap.pool.lock().unwrap().free_after_gc < bytes
            {
                break;
            }
        }
        Err(
            JvmError::out_of_memory(self.heap.capacity() as u64, bytes as u64, "Java heap space")
                .into(),
        )
    }

    fn publish(&mut self, id: usize, tag: u32) {
        let start = self.pending_entry & !SPLIT;
        self.heap.word32(start).store(tag, Relaxed);
        // 宽度、数组元素类和对象头全部就绪，并保护本轮新对象后才发布地址。
        self.heap.register_new(id as u32, 0, 1);
        self.heap.starts.publish(id as u32);
        if self.heap.roots.depth != 0 || self.full {
            self.heap.roots.temporary.push(id as u32);
        }
    }

    fn allocated(&mut self, id: usize, tag: u32) -> Result<usize, Throwable> {
        self.publish(id, tag);
        if self.full {
            self.full = false;
            let result = self.collect_for(Some(0));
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
        let id = self.malloc(instance_bytes(class) as usize)?;
        for &offset in &class.wide_offsets {
            let pos = self
                .heap
                .position(self.pending_entry, (OBJECT_HEADER_SIZE + offset) as usize);
            assert!(pos.is_multiple_of(8));
            self.heap.wide.insert(pos / 8);
        }
        self.allocated(id, class_bits(class.id as u32))
    }

    pub(crate) fn clone_instance(&mut self, id: u32, class: &Class) -> Result<usize, Throwable> {
        let copy = self.create_object(class)?;
        let from = self.heap.location(id);
        let to = self.heap.location(copy as u32);
        let mut i = 0;
        let layout = self
            .heap
            .concurrent()
            .map(|_| self.heap.fields.lock().unwrap()[&(class.id as u32)].clone());
        while i < class.instance_size as usize {
            if layout
                .as_ref()
                .is_some_and(|l| l.offsets.contains(&(i as u32)))
            {
                let value = self.heap.get_field_ptr(id, i as u32).unwrap_or(0);
                self.heap.put_field_reference(copy as u32, i as u32, value);
                i += 4;
                continue;
            }
            let src = self.heap.position(from, OBJECT_HEADER_SIZE as usize + i);
            let dst = self.heap.position(to, OBJECT_HEADER_SIZE as usize + i);
            let width = if self.heap.wide.contains(src / 8) {
                8
            } else {
                4
            };
            let bits = self.heap.read(src, width);
            self.heap.write(dst, width, bits);
            i += width;
        }
        Ok(copy)
    }
    fn allocate_array(&mut self, len: u32, width: u32) -> Result<usize, Throwable> {
        let aligned = array_bytes(len, width);
        let id = self.malloc(aligned as usize)?;
        let start = self.pending_entry & !SPLIT;
        self.heap.word32(start + 4).store(len, Relaxed);
        Ok(id)
    }

    pub(crate) fn basic_array(
        &mut self,
        atype: u8,
        len: u32,
        dimension: u8,
    ) -> Result<usize, Throwable> {
        let size = primitive_width(atype);
        assert_eq!(dimension, 1);
        let id = self.allocate_array(len, size)?;
        if size == 8 {
            let key = self.pending_entry;
            let mut skip = 1; // 首块的前 8 字节是两个 32 位头部单元。
            let mut set_wide = |start: usize, size: usize| {
                self.heap
                    .wide
                    .insert_range(start / 8 + skip, (start + size) / 8);
                skip = 0;
            };
            if key & SPLIT == 0 {
                set_wide(key, array_bytes(len, size) as usize);
            } else {
                for (start, len) in self.heap.segments.read().unwrap()[&key].blocks() {
                    set_wide(start, len);
                }
            }
        }
        self.allocated(id, u32::from(atype))
    }

    pub(crate) fn reference_array(
        &mut self,
        class_id: u32,
        len: u32,
        dimension: u8,
        atype: u8,
    ) -> Result<usize, Throwable> {
        let tag = if dimension == 1 {
            assert_eq!(atype, 12);
            reference_array_tag(class_id)
        } else {
            let layout = ((atype == 12).then_some(class_id), atype, dimension);
            let mut types = self.heap.array_types.lock().unwrap();
            let index = types.iter().position(|x| *x == layout).unwrap_or_else(|| {
                types.push(layout);
                types.len() - 1
            });
            class_bits(index as u32) | MULTI
        };
        let id = self.allocate_array(len, 4)?;
        self.allocated(id, tag)
    }
}

impl Heap {
    #[inline]
    pub(crate) fn address(&self, id: usize) -> usize {
        decode(id as u32)
    }

    #[inline]
    fn location(&self, id: u32) -> usize {
        let pos = decode(id);
        if self.concurrent().is_some() && self.split.contains(id as usize) {
            pos | SPLIT
        } else {
            pos
        }
    }

    #[inline]
    fn position(&self, key: usize, offset: usize) -> usize {
        if key & SPLIT == 0 {
            key + offset
        } else {
            self.segments.read().unwrap()[&key].position(offset)
        }
    }

    #[inline]
    fn at(&self, id: u32, offset: usize) -> usize {
        self.position(self.location(id), offset)
    }

    // 数据布局在对象发布前确定。两种原子访问绝不同时覆盖同一段内存。
    #[inline]
    fn word32(&self, pos: usize) -> &AtomicU32 {
        assert!(!self.wide.contains(pos / 8));
        let base = self.memory[pos / 8].as_ptr().cast::<u32>();
        // SAFETY: base 按 8 字节对齐，选择其中一个 4 字节单元。上面的宽度检查
        // 排除了 long 和 double。对象不可达并且清理完成后才能复用这段内存。
        unsafe { AtomicU32::from_ptr(base.add((pos / 4) & 1)) }
    }
    #[inline]
    fn word64(&self, pos: usize) -> &AtomicU64 {
        assert!(pos.is_multiple_of(8) && self.wide.contains(pos / 8));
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
        let pos = self.at(id, offset);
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
    fn header(&self, id: u32) -> u32 {
        self.header_at(self.location(id))
    }

    #[inline]
    fn header_at(&self, key: usize) -> u32 {
        let start = key & !SPLIT;
        debug_assert!(start.is_multiple_of(8) && !self.wide.contains(start / 8));
        let base = self.memory[start / 8].as_ptr();
        // SAFETY: 解码后的偏移指向 8 字节对齐的对象开头，首字固定为 32 位对象头。
        // 宽字段只可能位于头部之后，只访问第一个 u32，与分配时的原子写同宽。
        unsafe { AtomicU32::from_ptr(base.cast()).load(Relaxed) }
    }

    #[inline]
    pub(crate) fn instance_class(&self, id: u32) -> Option<u32> {
        let tag = self.header(id);
        (tag & SHAPE_MASK == 0).then_some(tag >> CLASS_SHIFT)
    }

    // GC 只需区分实例、基本类型数组和引用数组，不必解析多维数组的元素类。
    pub(crate) fn trace_array_or_class(&self, id: u32, mut visit: impl FnMut(u32)) -> Option<u32> {
        let key = self.location(id);
        let tag = self.header_at(key);
        if tag & SHAPE_MASK == 0 {
            return Some(tag >> CLASS_SHIFT);
        }
        if is_reference_array(tag) {
            let length = self.word32((key & !SPLIT) + 4).load(Relaxed) as usize;
            if key & SPLIT == 0 {
                for slot in &self.array_words32(key)[..length] {
                    let child = slot.load(SeqCst);
                    if child != 0 {
                        visit(child);
                    }
                }
            } else {
                for i in 0..length {
                    if let Some(child) = self.get_reference_array_element(id, i) {
                        visit(child as u32);
                    }
                }
            }
        }
        None
    }

    pub fn is_array(&self, id: usize) -> bool {
        self.header(id as u32) & SHAPE_MASK != 0
    }
    pub fn get_class(&self, id: u32) -> u32 {
        self.header(id) >> CLASS_SHIFT
    }
    pub fn get_object_class_id(&self, id: usize) -> Result<u32, Throwable> {
        self.instance_class(id as u32).ok_or_else(|| {
            Exception::IllegalArgumentException("Expected a non-array object".into()).into()
        })
    }
    pub fn get_array_length(&self, id: u32) -> u32 {
        self.word32(self.address(id as usize) + 4).load(Relaxed)
    }
    pub fn get_array_info(&self, id: u32) -> (Option<u32>, u8, u8) {
        let tag = self.header(id);
        match tag & SHAPE_MASK {
            12 => (Some(tag >> CLASS_SHIFT), 12, 1),
            UNRESOLVED_TYPE => (Some(UNRESOLVED_COMPONENT), 12, 1),
            MULTI => self.array_types.lock().unwrap()[(tag >> CLASS_SHIFT) as usize],
            atype => (None, atype as u8, 1),
        }
    }

    // 多维数组布局只追加，编号在本 VM 内不变。JIT 只查询已经登记的布局。
    pub(crate) fn outer_array_tag(&self, class: u32, atype: u8, rank: u8) -> Option<u32> {
        if atype == 12 && class == UNRESOLVED_COMPONENT {
            return None;
        }
        let layout = ((atype == 12).then_some(class), atype, rank.checked_add(1)?);
        let types = self.array_types.lock().unwrap();
        let index = types.iter().position(|x| *x == layout)?;
        Some(class_bits(index as u32) | MULTI)
    }

    pub(crate) fn unresolved_component(&self, id: u32) -> Result<String, Throwable> {
        self.unresolved_components
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or_else(|| JvmError::class_format("array", "Missing component type", None).into())
    }

    // 在一次数组操作内只解析一次数组引用。跨段数组保留段表标志。
    #[inline]
    pub(crate) fn array_view(&self, id: u32) -> Option<ArrayView<'_>> {
        let key = self.location(id);
        let tag = self.header_at(key);
        if tag & SHAPE_MASK == 0 {
            return None;
        }
        let len = self.word32((key & !SPLIT) + 4).load(Relaxed);
        let kind = if is_reference_array(tag) {
            12
        } else {
            tag as u8
        };
        Some(ArrayView {
            heap: self,
            id,
            key,
            len,
            kind,
        })
    }

    pub fn put_basic_array_element(&self, id: u32, index: usize, value: u64) {
        let key = self.location(id);
        let width = primitive_width(self.header_at(key) as u8) as usize;
        self.write(
            self.position(key, ARRAY_HEADER_SIZE as usize + index * width),
            width,
            value,
        );
    }
    pub fn get_basic_array_element(&self, id: u32, index: usize) -> (u8, Option<u64>) {
        let key = self.location(id);
        let kind = self.header_at(key) as u8;
        let width = primitive_width(kind) as usize;
        (
            kind,
            Some(self.read(
                self.position(key, ARRAY_HEADER_SIZE as usize + index * width),
                width,
            )),
        )
    }
    // 覆盖前保护旧值和新值。CAS 失败说明另一个线程抢先写入，必须重新保护实际旧值。
    pub(crate) fn store_reference(&self, slot: &AtomicU32, value: u32) {
        if let Some(gc) = self.concurrent() {
            if gc.marker.is_active() {
                gc.marker.protect(value);
                let mut old = slot.load(SeqCst);
                loop {
                    gc.marker.protect(old);
                    match slot.compare_exchange(old, value, SeqCst, SeqCst) {
                        Ok(_) => return,
                        Err(seen) => old = seen,
                    }
                }
            }
        }
        slot.store(value, SeqCst);
    }

    // JIT 已验证这个地址是连续对象或数组的引用槽。沿用堆内宽度检查和覆盖屏障。
    pub(crate) fn jit_store_reference(&self, address: usize, value: u32) {
        let offset = address - self.memory.as_ptr() as usize;
        self.store_reference(self.word32(offset), value);
    }

    // JIT 已验证连续布局、数组类型和范围。取一次视图，对每个旧值执行同一写屏障。
    pub(crate) fn store_refs(&self, id: u32, index: u32, first: u32, stride: u32, count: u32) {
        let words = self.array_words32(self.location(id));
        for (n, slot) in words[index as usize..(index + count) as usize]
            .iter()
            .enumerate()
        {
            self.store_reference(slot, first + n as u32 * stride);
        }
    }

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

    // 批量读取两个普通字段。布局和偏移只核对一次，起始位和实际类逐个核对。
    pub(crate) fn jit_field_reader(
        &self,
        space: &Metaspace,
        class: u32,
        a: u32,
        b: u32,
    ) -> Option<FieldReader<'_>> {
        let layout = space.classes.get(class as usize)?;
        if !layout.wide_offsets.is_empty()
            || !(a | b).is_multiple_of(4)
            || a.max(b).checked_add(4)? > layout.instance_size
        {
            return None;
        }
        let size = instance_bytes(layout) as usize;
        let tag = class_bits(class);
        let index = |offset| (OBJECT_HEADER_SIZE + offset) as usize / 4;
        let (a, b) = (index(a), index(b));
        Some(FieldReader {
            heap: self,
            tag,
            size,
            a,
            b,
        })
    }

    pub(crate) fn jit_reference_length(&self, id: u32, class: u32) -> Option<u32> {
        (self.contiguous(id) && self.header(id) == reference_array_tag(class))
            .then(|| self.get_array_length(id))
    }

    // 在尚未发布的新数组内填写引用。闭包只能读旧表、写新表，失败时旧表保持原样。
    pub(crate) fn jit_grow_references(
        &mut self,
        space: &Metaspace,
        old: u32,
        class: u32,
        n: u32,
        fill: impl FnOnce(&Heap, &[AtomicU32], &[AtomicU32]) -> bool,
    ) -> Option<u32> {
        let len = n.checked_mul(2)?;
        let tag = reference_array_tag(class);
        if !self.contiguous(old) || self.header(old) != tag || self.get_array_length(old) != n {
            return None;
        }
        let mut alloc = self.jit_alloc(space);
        let id = alloc.allocate_array(len, 4).ok()?;
        let start = alloc.pending_entry;
        let heap = &*alloc.heap;
        let src = &heap.array_words32(decode(old))[..n as usize];
        // SAFETY: jit_alloc 只预留连续空间。新数组的头和元素全部是 32 位槽。
        let words = unsafe { heap.narrow_words(start, array_bytes(len, 4) as usize) };
        let dst = &words[2..];
        if !fill(heap, src, dst) {
            // 尚未发布起始位，清除长度和已填的引用后即可复用。大数组可能跨区域。
            for slot in words {
                slot.store(0, Relaxed);
            }
            heap.starts.reserve(start, heap.local.cursor - 8);
            alloc.heap.local.cursor = start;
            return None;
        }
        // 新对象在标记期被直接标为存活，先保护预填的子引用。
        if let Some(gc) = heap.concurrent().filter(|gc| gc.marker.is_active()) {
            for slot in dst {
                gc.marker.protect(slot.load(Relaxed));
            }
            for slot in src {
                heap.store_reference(slot, 0);
            }
        } else {
            std::sync::atomic::fence(Release);
            for slot in src {
                slot.store(0, Relaxed);
            }
        }
        // jit_alloc 不会触发 GC，预留成功后不会再分配。
        debug_assert!(!alloc.full);
        alloc.publish(id, tag);
        Some(id as u32)
    }

    // 只对连续的窄数组建立视图，不包含头部。
    fn array_words32(&self, start: usize) -> &[AtomicU32] {
        assert_eq!(start & SPLIT, 0);
        let tag = self.word32(start).load(Relaxed);
        let width = array_width(tag);
        assert!(width <= 4);
        let len = self.word32(start + 4).load(Relaxed);
        let size = array_bytes(len, width) as usize;
        // SAFETY: 已确认是连续窄数组，长度取自数组头。复制期间没有安全点。
        let header = ARRAY_HEADER_SIZE as usize;
        unsafe { self.narrow_words(start + header, size - header) }
    }

    // 调用者必须确认整个范围已分配给同一连续对象，且只按 32 位原子宽度访问。
    #[inline]
    unsafe fn narrow_words(&self, start: usize, size: usize) -> &[AtomicU32] {
        debug_assert!((start | size).is_multiple_of(8));
        debug_assert!((start / 8..(start + size) / 8).all(|word| !self.wide.contains(word)));
        let words = &self.memory[start / 8..][..size / 8];
        // SAFETY: 底层存储按 8 字节对齐，调用者保证切片范围内的原子宽度。
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<AtomicU32>(), words.len() * 2) }
    }

    // 一段内的原子复制。byte/short 只在目标字的边缘做 CAS，完整的字一次写入。
    fn copy_segment(
        &self,
        src: usize,
        dst: usize,
        bytes: usize,
        width: usize,
        reverse: bool,
        refs: bool,
    ) {
        let mut left = bytes;
        while left != 0 {
            let edge = if reverse { left } else { bytes - left };
            let step = if width < 4 && left >= 4 && (dst + edge).is_multiple_of(4) {
                4
            } else {
                width
            };
            let pos = if reverse { left - step } else { edge };
            let (from, to) = (src + pos, dst + pos);
            if refs {
                self.store_reference(self.word32(to), self.word32(from).load(Acquire));
            } else if step == 8 {
                self.word64(to)
                    .store(self.word64(from).load(Acquire), Release);
            } else if step == 4 {
                let shift = (from & 3) * 8;
                let mut bits = self.word32(from).load(Acquire);
                if shift != 0 {
                    let high = self.word32(from + 3).load(Acquire);
                    bits = (bits >> shift) | (high << (32 - shift));
                }
                self.word32(to).store(bits, Release);
            } else {
                self.write(to, step, self.read(from, step));
            }
            left -= step;
        }
    }

    // System.arraycopy 在解释器和 JIT 中共用的路径。失败前不修改目标。
    #[inline]
    pub(crate) fn try_copy_primitive(
        &self,
        src: u32,
        from: u32,
        dst: u32,
        to: u32,
        len: u32,
    ) -> bool {
        if src == dst || src == 0 || dst == 0 {
            return false;
        }
        let a = self.location(src);
        let b = self.location(dst);
        if (a | b) & SPLIT != 0 {
            return false;
        }
        let tag = self.word32(a).load(Relaxed);
        if tag != self.word32(b).load(Relaxed) || !matches!(tag, 4..=6 | 8..=10) {
            return false;
        }
        // 使用宽加法防止溢出。负下标转为 u32 后也会被拒绝。
        let fits = |base, pos: u32| {
            let length = self.word32(base + 4).load(Relaxed);
            u64::from(pos) + u64::from(len) <= u64::from(length)
        };
        if !fits(a, from) || !fits(b, to) {
            return false;
        }
        let width = primitive_width(tag as u8) as usize;
        let from = from as usize * width;
        let to = to as usize * width;
        let bytes = len as usize * width;
        let start = a + ARRAY_HEADER_SIZE as usize + from;
        let target = b + ARRAY_HEADER_SIZE as usize + to;
        if len == 1 {
            self.write(target, width, self.read(start, width));
            return true;
        }
        if (from | to | bytes) & 3 == 0 {
            // 已检查两端的类型和范围，直接取这次复制的整字，避免重读数组头。
            let words = |pos: usize| {
                let skip = pos & 7;
                // SAFETY: 数组连续且只含窄槽。向外对齐到 8 字节不会越过数组的尾部填充。
                let view =
                    unsafe { self.narrow_words(pos - skip, (bytes + skip).next_multiple_of(8)) };
                &view[skip / 4..(skip + bytes) / 4]
            };
            Self::copy_aligned_words(words(start), words(target));
        } else {
            self.copy_words(a, from, b, to, bytes, width);
        }
        true
    }

    #[inline]
    fn copy_aligned_words(src: &[AtomicU32], dst: &[AtomicU32]) {
        #[cfg(all(target_arch = "aarch64", target_feature = "neon", not(miri)))]
        let (src, dst) = {
            let (reads, tail) = src.as_chunks::<4>();
            let (writes, rest) = dst.as_chunks::<4>();
            Self::copy_neon(reads, writes);
            (tail, rest)
        };
        for (x, y) in src.iter().zip(dst) {
            y.store(x.load(Acquire), Release);
        }
    }

    // 每组 16 字节。主循环一次搬 4 组，最后处理不足 4 组的部分。
    #[cfg(all(target_arch = "aarch64", target_feature = "neon", not(miri)))]
    #[inline]
    fn copy_neon(src: &[[AtomicU32; 4]], dst: &[[AtomicU32; 4]]) {
        let groups = src.len().min(dst.len());
        if groups == 0 {
            return;
        }
        // 将复制前的访问排在目标写入之前，将源读取排在复制后的访问之前。
        std::sync::atomic::fence(Release);
        // SAFETY: 两端是不同数组内对齐的 32 位单元，期间没有安全点。
        // LD1/ST1 的 .4s 按每个 32 位元素访存，不能换成整宽的 LDR/STR Q。
        unsafe {
            std::arch::asm!(
                "cbz {blocks}, 3f",
                "2:",
                "ld1 {{v0.4s, v1.4s, v2.4s, v3.4s}}, [{src}], #64",
                "st1 {{v0.4s, v1.4s, v2.4s, v3.4s}}, [{dst}], #64",
                "subs {blocks}, {blocks}, #1",
                "b.ne 2b",
                "3:",
                "cbz {tail}, 5f",
                "4:",
                "ld1 {{v0.4s}}, [{src}], #16",
                "st1 {{v0.4s}}, [{dst}], #16",
                "subs {tail}, {tail}, #1",
                "b.ne 4b",
                "5:",
                src = inout(reg) src.as_ptr() => _,
                dst = inout(reg) dst.as_ptr() => _,
                blocks = inout(reg) groups / 4 => _,
                tail = inout(reg) groups % 4 => _,
                out("v0") _, out("v1") _, out("v2") _, out("v3") _,
                options(nostack),
            );
        }
        std::sync::atomic::fence(Acquire);
    }

    // 源和目标均按 4 字节对齐，末尾不足一字的部分仍需保留相邻元素。
    #[inline]
    fn copy_aligned(&self, a: usize, from: usize, b: usize, to: usize, bytes: usize, width: usize) {
        let start = a + ARRAY_HEADER_SIZE as usize + from;
        let target = b + ARRAY_HEADER_SIZE as usize + to;
        let end = bytes & !3;
        if end == 4 {
            self.word32(target)
                .store(self.word32(start).load(Acquire), Release);
        } else if end != 0 {
            let src = &self.array_words32(a)[from / 4..(from + end) / 4];
            let dst = &self.array_words32(b)[to / 4..(to + end) / 4];
            Self::copy_aligned_words(src, dst);
        }
        if end < bytes {
            self.copy_segment(start + end, target + end, bytes - end, width, false, false);
        }
    }

    #[inline]
    fn copy_words(&self, a: usize, from: usize, b: usize, to: usize, bytes: usize, width: usize) {
        if (from | to) & 3 == 0 {
            self.copy_aligned(a, from, b, to, bytes, width);
        } else {
            self.copy_unaligned(a, from, b, to, bytes, width);
        }
    }

    fn copy_unaligned(
        &self,
        a: usize,
        from: usize,
        b: usize,
        to: usize,
        bytes: usize,
        width: usize,
    ) {
        let start = a + ARRAY_HEADER_SIZE as usize + from;
        let target = b + ARRAY_HEADER_SIZE as usize + to;
        let head = (to.wrapping_neg() & 3).min(bytes);
        let end = head + ((bytes - head) & !3);
        let shift = ((from + head) & 3) * 8;
        if head == end {
            self.copy_segment(start, target, bytes, width, false, false);
            return;
        }
        if head != 0 {
            self.copy_segment(start, target, head, width, false, false);
        }
        // 首部补齐后两端可能已经同时对齐，只有仍然错位时才要合并相邻字。
        if shift == 0 {
            self.copy_aligned(a, from + head, b, to + head, bytes - head, width);
            return;
        }
        let src = &self.array_words32(a)[(from + head) / 4..(from + end).div_ceil(4)];
        let dst = &self.array_words32(b)[(to + head) / 4..(to + end) / 4];
        let mut low = src[0].load(Acquire);
        for (x, y) in src[1..].iter().zip(dst) {
            let high = x.load(Acquire);
            y.store((low >> shift) | (high << (32 - shift)), Release);
            low = high;
        }
        if end < bytes {
            self.copy_segment(start + end, target + end, bytes - end, width, false, false);
        }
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
        let source = self.location(src);
        let target = self.location(dst);
        let header = self.header_at(source);
        let refs = is_reference_array(header);
        let width = array_width(header) as usize;
        if (source | target) & SPLIT != 0 {
            // 仅在源或目的跨段时重新查表。逆向复制从最后一个字节开始。
            let span = |key, offset| {
                if key & SPLIT == 0 {
                    (key + offset, usize::MAX)
                } else {
                    self.segments.read().unwrap()[&key].span(offset, reverse)
                }
            };
            let header = ARRAY_HEADER_SIZE as usize;
            let mut left = len * width;
            while left != 0 {
                let offset = header
                    + if reverse {
                        left - 1
                    } else {
                        len * width - left
                    };
                let (a, read) = span(source, src_pos * width + offset);
                let (b, write) = span(target, dst_pos * width + offset);
                let count = left.min(read).min(write);
                let back = if reverse { count - 1 } else { 0 };
                self.copy_segment(a - back, b - back, count, width, reverse, refs);
                left -= count;
            }
            return;
        }
        let from = src_pos * width;
        let to = dst_pos * width;
        let bytes = len * width;
        if !refs && width <= 4 && src != dst {
            self.copy_words(source, from, target, to, bytes, width);
            return;
        }
        // 只合并两端对齐的完整字。零散的 byte/char 仍用原来的 CAS 保留相邻元素。
        if width <= 4 && from.is_multiple_of(4) && to.is_multiple_of(4) && bytes.is_multiple_of(4) {
            let source = &self.array_words32(source)[from / 4..(from + bytes) / 4];
            let target = &self.array_words32(target)[to / 4..(to + bytes) / 4];
            let pairs = source.iter().zip(target);
            let copy = |(a, b): (&AtomicU32, &AtomicU32)| {
                if refs {
                    self.store_reference(b, a.load(Acquire));
                } else {
                    b.store(a.load(Acquire), Release);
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
            let a = source / 8 + 1 + src_pos;
            let b = target / 8 + 1 + dst_pos;
            let source = &self.memory[a..a + len];
            let target = &self.memory[b..b + len];
            for i in 0..len {
                let n = if reverse { len - i - 1 } else { i };
                target[n].store(source[n].load(Acquire), Release);
            }
            return;
        }
        // 未对齐的 byte/char/short 数组也可按目标字批量复制，只有边缘需要 CAS。
        let header = ARRAY_HEADER_SIZE as usize;
        self.copy_segment(
            source + header + from,
            target + header + to,
            bytes,
            width,
            reverse,
            false,
        );
    }

    // 连续分配一个 String 和它的 char[]。只有本线程的分配区
    // 能装下两者时才提交，不补充 TLAB，也不触发 GC。
    pub(crate) fn try_string_pair(
        &mut self,
        class: &Class,
        value: u32,
        len: u32,
        fill: impl FnOnce(&Heap, u32),
    ) -> Option<u32> {
        let bytes = usize::try_from(array_bytes(len, 2)).ok()?;
        let total = bytes + instance_bytes(class) as usize;
        if !class.wide_offsets.is_empty() {
            return None;
        }
        debug_assert!(value.is_multiple_of(4) && value + 4 <= class.instance_size);
        let start = self.try_local(total)?;
        let array_id = encode(start);
        let id = encode(start + bytes);
        let object = start + bytes;
        self.word32(start).store(5, Relaxed);
        self.word32(start + 4).store(len, Relaxed);
        // 复制操作按引用访问数组。写完全部内容后才发布引用它的 String。
        self.register_new(array_id, id - array_id, 2);
        self.starts.publish(array_id);
        fill(self, array_id);
        self.word32(object)
            .store(class_bits(class.id as u32), Relaxed);
        self.word32(object + (OBJECT_HEADER_SIZE + value) as usize)
            .store(array_id, Relaxed);
        self.starts.publish(id);
        if self.roots.depth != 0 {
            self.roots.temporary.extend([array_id, id]);
        }
        Some(id)
    }

    // 只从左到右填充新 char[]，奇数起点保留前一段末尾的字符。
    pub(crate) fn init_chars(&self, id: u32, offset: usize, mut units: &[u16]) {
        let start = self.location(id);
        debug_assert!(offset + units.len() <= self.char_array(id).unwrap().len);
        if start & SPLIT != 0 {
            for (i, &unit) in units.iter().enumerate() {
                self.put_basic_array_element(id, offset + i, unit.into());
            }
            return;
        }
        let words = self.array_words32(start);
        if offset % 2 == 1 && !units.is_empty() {
            let word = &words[offset / 2];
            let low = word.load(Relaxed) & 0xffff;
            word.store(low | (u32::from(units[0]) << 16), Relaxed);
            units = &units[1..];
        }
        let words = &words[offset.div_ceil(2)..];
        for (word, pair) in words.iter().zip(units.chunks_exact(2)) {
            word.store(u32::from(pair[0]) | (u32::from(pair[1]) << 16), Relaxed);
        }
        if units.len() % 2 == 1 {
            words[units.len() / 2].store(u32::from(units[units.len() - 1]), Relaxed);
        }
    }

    #[inline]
    pub(crate) fn char_array(&self, id: u32) -> Option<Chars<'_>> {
        let start = self.location(id);
        let header = start & !SPLIT;
        if self.word32(header).load(Relaxed) != (5) {
            return None;
        }
        Some(Chars {
            heap: self,
            start,
            len: self.word32(header + 4).load(Relaxed) as usize,
        })
    }

    pub fn get_field_ptr(&self, id: u32, offset: u32) -> Option<u32> {
        if let Some(gc) = self.concurrent() {
            // 偏移只能快速排除，普通对象也可能在同一偏移存放强引用。
            if gc.marker.is_active()
                && gc.marker.referent.get() == Some(&offset)
                && self.is_reference_object(id)
            {
                return gc.marker.weak_read(|| self.raw_reference(id, offset));
            }
        }
        self.raw_reference(id, offset)
    }

    fn is_reference_object(&self, id: u32) -> bool {
        let Some(class) = self.instance_class(id) else {
            return false;
        };
        self.fields
            .lock()
            .unwrap()
            .get(&class)
            .is_some_and(|layout| !matches!(layout.kind, ReferenceKind::Strong))
    }

    pub(crate) fn raw_reference(&self, id: u32, offset: u32) -> Option<u32> {
        let value = self.get_field_i32(id, offset) as u32;
        (value != 0).then_some(value)
    }
    #[inline]
    fn field_at(&self, id: u32, offset: u32) -> usize {
        self.at(id, OBJECT_HEADER_SIZE as usize + offset as usize)
    }

    pub fn get_field_i8(&self, id: u32, offset: u32) -> i8 {
        self.read(self.field_at(id, offset), 1) as i8
    }
    pub fn put_field_i8(&self, id: u32, offset: u32, value: i8) {
        self.write(self.field_at(id, offset), 1, value as u64);
    }
    pub fn get_field_i16(&self, id: u32, offset: u32) -> i16 {
        self.read(self.field_at(id, offset), 2) as i16
    }
    pub fn put_field_i16(&self, id: u32, offset: u32, value: i16) {
        self.write(self.field_at(id, offset), 2, value as u64);
    }

    // 只有独占完整原子单元的数值字段可放宽顺序，引用仍走独立的 GC 屏障。
    #[inline]
    pub(crate) fn load_field32(&self, id: u32, offset: u32, order: Ordering) -> u32 {
        self.word32(self.field_at(id, offset)).load(order)
    }
    #[inline]
    pub(crate) fn store_field32(&self, id: u32, offset: u32, bits: u32, order: Ordering) {
        self.word32(self.field_at(id, offset)).store(bits, order);
    }
    #[inline]
    pub(crate) fn load_field64(&self, id: u32, offset: u32, order: Ordering) -> u64 {
        self.word64(self.field_at(id, offset)).load(order)
    }
    #[inline]
    pub(crate) fn store_field64(&self, id: u32, offset: u32, bits: u64, order: Ordering) {
        self.word64(self.field_at(id, offset)).store(bits, order);
    }

    #[inline]
    pub fn get_field_i32(&self, id: u32, offset: u32) -> i32 {
        self.read(self.field_at(id, offset), 4) as i32
    }
    #[inline]
    pub fn put_field_i32(&self, id: u32, offset: u32, value: i32) {
        self.write(self.field_at(id, offset), 4, value as u64);
    }
    pub fn get_field_i64(&self, id: u32, offset: u32) -> i64 {
        self.read(self.field_at(id, offset), 8) as i64
    }
    pub fn put_field_i64(&self, id: u32, offset: u32, value: i64) {
        self.write(self.field_at(id, offset), 8, value as u64);
    }
    pub fn get_field_f32(&self, id: u32, offset: u32) -> f32 {
        f32::from_bits(self.read(self.field_at(id, offset), 4) as _)
    }
    pub fn put_field_f32(&self, id: u32, offset: u32, value: f32) {
        self.write(self.field_at(id, offset), 4, value.to_bits() as u64);
    }
    pub fn get_field_f64(&self, id: u32, offset: u32) -> f64 {
        f64::from_bits(self.read(self.field_at(id, offset), 8) as _)
    }
    pub fn put_field_f64(&self, id: u32, offset: u32, value: f64) {
        self.write(self.field_at(id, offset), 8, value.to_bits());
    }
    pub fn put_field_reference(&self, id: u32, offset: u32, value: u32) {
        self.store_reference(self.word32(self.field_at(id, offset)), value);
    }

    pub(crate) fn cas_reference(&self, id: u32, offset: u32, old: u32, new: u32) -> bool {
        self.compare_exchange(
            id,
            OBJECT_HEADER_SIZE as usize + offset as usize,
            4,
            old.into(),
            new.into(),
        )
    }

    pub fn put_field_u32(&self, id: u32, offset: u32, value: u32) {
        self.put_field_reference(id, offset, value);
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
        self.protect(id);
        if let Loader::User(loader) = loader {
            self.protect(loader);
        }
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
        let pool = self.str_pool.lock().unwrap();
        let read = || pool.get(units).copied();
        match self.concurrent() {
            Some(gc) => gc.marker.weak_read(read),
            None => read(),
        }
    }
    pub fn intern_string(&self, units: Vec<u16>, id: u32) -> u32 {
        let mut pool = self.str_pool.lock().unwrap();
        let current = pool.entry(units).or_insert(id);
        if let Some(gc) = self.concurrent() {
            if gc.marker.weak_read(|| Some(*current)).is_none() {
                *current = id;
            }
        }
        *current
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_copy_matches_copy_within_for_every_primitive_layout() {
        check_array_copies(&mut Heap::with_limit(4096));
    }

    #[test]
    fn primitive_copies_preserve_both_edges() {
        const N: u32 = 140;
        let mut heap = Heap::with_limit(8192);
        for atype in [4, 5, 6, 8, 9, 10] {
            let src = heap.create_basic_array(atype, N, 1).unwrap() as u32;
            let dst = heap.create_basic_array(atype, N, 1).unwrap() as u32;
            let mask = if atype == 4 {
                1
            } else {
                (1u64 << (8 * primitive_width(atype))) - 1
            };
            let value = |i: u32| (u64::from(i + 1) * 0x8172_6355) & mask;
            for i in 0..N {
                heap.put_basic_array_element(src, i as usize, value(i));
            }
            for from in 0..4 {
                for to in 0..4 {
                    for len in [
                        0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 23, 24, 25, 31, 32, 33, 47, 48, 49,
                        63, 64, 65, 95, 96, 97, 129, 137,
                    ] {
                        for i in 0..N {
                            heap.put_basic_array_element(dst, i as usize, mask);
                        }
                        assert!(heap.try_copy_primitive(src, from, dst, to, len));
                        for i in 0..N {
                            let expected = if (to..to + len).contains(&i) {
                                value(i - to + from)
                            } else {
                                mask
                            };
                            assert_eq!(
                                heap.get_basic_array_element(dst, i as usize).1,
                                Some(expected),
                                "type={atype} from={from} to={to} len={len} index={i}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn rejected_primitive_copies_leave_the_destination_untouched() {
        let mut heap = Heap::with_limit(4096);
        let src = heap.create_basic_array(5, 66, 1).unwrap() as u32;
        let dst = heap.create_basic_array(5, 66, 1).unwrap() as u32;
        let shorts = heap.create_basic_array(9, 66, 1).unwrap() as u32;
        for i in 0..66 {
            heap.put_basic_array_element(dst, i, i as u64 + 1);
        }
        assert!(heap.try_copy_primitive(src, 66, dst, 66, 0));
        for (from, to, len) in [
            (0, 0, 67),
            (3, 0, 64),
            (0, 3, 64),
            (67, 0, 0),
            (0, 67, 0),
            (u32::MAX, 0, 2),
            (0, u32::MAX, 2),
        ] {
            assert!(!heap.try_copy_primitive(src, from, dst, to, len));
        }
        assert!(!heap.try_copy_primitive(dst, 0, dst, 1, 16));
        assert!(!heap.try_copy_primitive(shorts, 0, dst, 0, 16));
        for i in 0..66 {
            assert_eq!(heap.get_basic_array_element(dst, i).1, Some(i as u64 + 1));
        }
    }

    #[test]
    fn aborted_resize_preserves_old_slots_and_clears_unpublished_space() {
        for concurrent in [false, true] {
            let space = Metaspace::create();
            let mut heap = Heap::with_limit(4096);
            if concurrent {
                heap.enable_concurrent_gc().unwrap();
            }
            let old = heap.create_reference_array(0, 16, 1, 12).unwrap() as u32;
            heap.put_reference_array_element(old, 0, old.into());
            let ids = heap.live_ids();
            let failed = heap.jit_grow_references(&space, old, 0, 16, |_, _, dst| {
                dst[17].store(old, Relaxed);
                false
            });
            assert!(failed.is_none());
            assert_eq!(heap.live_ids(), ids);
            assert_eq!(heap.get_reference_array_element(old, 0), Some(old.into()));
            let new = heap
                .jit_grow_references(&space, old, 0, 16, |_, _, dst| {
                    assert!(dst.iter().all(|slot| slot.load(Relaxed) == 0));
                    dst[1].store(old, Relaxed);
                    true
                })
                .unwrap();
            assert_eq!(heap.get_reference_array_element(old, 0), None);
            assert_eq!(heap.get_reference_array_element(new, 1), Some(old.into()));
        }
    }

    #[test]
    fn paired_reads_require_a_published_narrow_instance_of_the_exact_class() {
        let mut heap = Heap::with_limit(1024);
        let mut space = Metaspace::create();
        let mut plain = Class::new();
        plain.id = space.classes.len();
        let id = plain.id as u32;
        plain.instance_size = 16;
        let obj = heap.create_object(&plain).unwrap() as u32;
        heap.put_field_i32(obj, 0, 17);
        heap.put_field_i32(obj, 12, -1);
        space.classes.push(plain);
        let mut wide = Class::new();
        wide.id = space.classes.len();
        wide.instance_size = 16;
        wide.wide_offsets.push(4);
        let other = heap.create_object(&wide).unwrap() as u32;
        space.classes.push(wide);
        let fields = heap.jit_field_reader(&space, id, 0, 12).unwrap();
        assert_eq!(fields.read(obj), Some((17, u32::MAX)));
        assert_eq!(fields.read(0), None);
        assert_eq!(fields.read(obj + 1), None);
        assert_eq!(fields.read(other), None);
        assert!(heap.jit_field_reader(&space, id, 2, 12).is_none());
        assert!(heap.jit_field_reader(&space, id, 0, 16).is_none());
        assert!(heap.jit_field_reader(&space, id + 1, 0, 12).is_none());
    }

    #[test]
    fn split_arrays_copy_in_both_directions_and_instances_keep_field_widths() {
        let mut heap = Heap::with_limit(1024);
        heap.enable_concurrent_gc().unwrap();
        for i in 0..128 {
            let id = heap.create_basic_array(8, 0, 1).unwrap();
            if i % 2 == 0 {
                heap.roots.temporary.push(id as u32);
            }
        }
        heap.standalone().collect().unwrap();
        // 剩下的空洞只有 8 字节。JIT 在分配前退出，解释器仍能使用分段空间。
        let free = heap.free_bytes();
        assert!(heap
            .jit_alloc(&Metaspace::create())
            .basic_array(10, 2, 1)
            .is_err());
        assert_eq!(heap.free_bytes(), free);
        assert_eq!(heap.split_count.load(Acquire), 0);
        check_array_copies(&mut heap);
        let mut class = Class::new();
        class.instance_size = 24;
        class.wide_offsets.push(12);
        let obj = heap.create_object(&class).unwrap() as u32;
        heap.put_field_i32(obj, 4, -13);
        heap.put_field_i64(obj, 12, i64::MIN);
        heap.put_field_i16(obj, 20, -200);
        let copy = heap.clone_instance(obj, &class).unwrap() as u32;
        assert_ne!(heap.location(copy) & SPLIT, 0);
        assert!(heap.split_count.load(Acquire) > 0);
        assert_eq!(heap.get_field_i32(copy, 4), -13);
        assert_eq!(heap.get_field_i64(copy, 12), i64::MIN);
        assert_eq!(heap.get_field_i16(copy, 20), -200);
        heap.roots.temporary.clear();
        heap.standalone().collect().unwrap();
        assert!(heap.segments.read().unwrap().is_empty());
        assert_eq!(heap.split_count.load(Acquire), 0);
        assert_eq!(heap.free_bytes(), 1024);
    }

    fn check_array_copies(heap: &mut Heap) {
        const N: usize = 9;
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
    fn string_pair_needs_two_ids_and_space_in_the_current_tlab() {
        let mut heap = Heap::with_limit(256 * 1024);
        let mut string = Class::new();
        string.instance_size = 8;
        string.id = 7;
        assert_eq!(
            heap.try_string_pair(&string, 0, 1, |_, _| unreachable!()),
            None
        );
        heap.create_basic_array(5, 3, 1).unwrap();
        let base = heap.roots.enter();
        for units in [&[][..], &[0xd800], &[0, 0xffff], &[1, 2, 3]] {
            let id = heap
                .try_string_pair(&string, 0, units.len() as u32, |heap, array| {
                    heap.init_chars(array, 0, units);
                })
                .unwrap();
            assert_eq!(heap.instance_class(id), Some(7));
            let array = heap.raw_reference(id, 0).unwrap();
            assert_eq!(
                heap.char_array(array).unwrap().iter().collect::<Vec<_>>(),
                units
            );
            assert_eq!(heap.get_field_i32(id, 4), 0);
            assert!(heap.roots.temporary.ends_with(&[array, id]));
        }
        heap.roots.leave(base);
        let cursor = heap.local.cursor;
        assert_eq!(
            heap.try_string_pair(&string, 0, 2048, |_, _| unreachable!()),
            None
        );
        assert_eq!(heap.local.cursor, cursor);
    }

    #[test]
    fn concurrent_sweep_joins_free_ranges_without_crossing_live_objects() {
        let mut heap = Heap::with_limit(512 * 1024);
        heap.enable_concurrent_gc().unwrap();
        let mut class = Class::new();
        class.id = 7;
        class.instance_size = 4;
        for _ in 0..2 {
            for _ in 0..9000 {
                heap.create_object(&class).unwrap();
            }
            // 同种数组的实际大小不同。保留中间的对象，检查两边的空闲段。
            for len in [1, 9, 17] {
                heap.create_basic_array(8, len, 1).unwrap();
            }
            let id = heap.create_object(&class).unwrap() as u32;
            heap.put_field_i32(id, 0, 42);
            heap.roots.temporary.push(id);
        }
        heap.standalone().collect().unwrap();
        assert_eq!(heap.free_bytes(), heap.capacity() - 16);
        assert_eq!(heap.live_ids(), heap.roots.temporary);
        for &id in &heap.roots.temporary {
            assert_eq!(heap.get_field_i32(id, 0), 42);
        }
        heap.roots.temporary.clear();
        heap.standalone().collect().unwrap();
        assert_eq!(heap.pool.lock().unwrap().blocks.largest(), heap.capacity());
    }

    #[test]
    fn concurrent_sweep_preserves_unallocated_space_in_the_tlab() {
        let mut heap = Heap::with_limit(256 * 1024);
        heap.enable_concurrent_gc().unwrap();
        heap.create_basic_array(5, 3, 1).unwrap();
        let next = encode(heap.local.cursor);
        // 显式请求回收的线程会归还自己的空闲空间，其他线程的分配区应继续有效。
        heap.fork().standalone().collect().unwrap();
        assert_eq!(heap.collection_count(), 1);
        let mut string = Class::new();
        string.instance_size = 8;
        string.id = 7;
        let id = heap
            .try_string_pair(&string, 0, 1, |heap, array| {
                assert_eq!(array, next);
                heap.init_chars(array, 0, &[42]);
            })
            .unwrap();
        assert_eq!(heap.raw_reference(id, 0), Some(next));
        assert_eq!(heap.char_array(next).unwrap().iter().next(), Some(42));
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
    fn compaction_reclaims_tlab_gaps_between_pinned_objects_on_all_threads() {
        let mut a = Heap::with_limit(256 * 1024);
        let mut b = a.fork();
        let first = a.create_basic_array(10, 2, 1).unwrap() as u32;
        let second = b.create_basic_array(11, 1, 1).unwrap() as u32;
        let third = a.create_basic_array(8, 3, 1).unwrap() as u32;
        assert!(a.address(third as usize) < a.address(second as usize));
        b.put_array_element(second, 0, u64::MAX);
        a.put_array_element(third, 1, 99);
        let old = b.address(second as usize);
        a.roots.temporary.extend([second, third]);
        a.standalone().collect().unwrap();
        assert_eq!(a.capacity() - a.free_bytes(), 32);
        assert_eq!(a.address(third as usize), 16);
        assert_eq!(b.address(second as usize), old);
        let x = a.create_basic_array(10, 2, 1).unwrap() as u32;
        let y = b.create_basic_array(10, 2, 1).unwrap() as u32;
        assert_ne!(x, y);
        assert_eq!(x, first);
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
