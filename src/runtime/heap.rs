use std::collections::HashMap;

use crate::{
    classfile::class::{Class, FieldAccessFlag},
    common::stack_frame::StackFrame,
    common::{
        error::{JvmError, Throwable},
        param::DataType,
    },
    memory::gc::{scan_current, Collector, Roots},
    runtime::metaspace::Metaspace,
    utils::u8c,
};
// 常量定义
pub const DEFAULT_HEAP_SIZE: usize = 4 * 1024 * 1024;
//对象头（2个字节，第1位 1）+ class_id（4个字节） = 6字节
pub(crate) const OBJECT_HEADER_SIZE: u32 = 6;
//数组对象头（2个字节，第1位 0,第 2 位 1）+ 数组长度(4字节） +维度(预留1个字节）+ data_type（1个字节) = 8字节
pub(crate) const ARRAY_HEADER_SIZE_BASIC: u32 = 8;
//对象头（2个字节，第1位 0,第2位 1 如果atype != 12 第3位为0否则为1）  + 数组长度4个字节 +  维度 1个字节   + class_id 4个字节  = 11字节
pub(crate) const ARRAY_HEADER_SIZE_REFERENCE: u32 = 11;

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

pub struct Heap {
    memory: Vec<u8>,
    // ID 0 始终表示 null。order 按物理地址递增，ID 本身可以复用。
    pub(crate) address_map: Vec<u32>,
    pub(crate) order: Vec<u32>,
    free_ids: Vec<u32>,
    pub(crate) used: usize,
    str_pool: HashMap<Vec<u16>, u32>,
    pub(crate) class_pool: HashMap<String, u32>,
    pub(crate) roots: Roots,
    collector: Option<Collector>,
    pub(crate) collections: usize,
    pub trace_gc: bool,
    // 仅记录分配数组时尚无 class ID 的引用类型，避免丢失数组元素类型。
    pub(crate) unresolved_components: HashMap<u32, String>,
    // 按 FileDescriptor 对象 ID 共享文件位置。堆释放时一并关闭未显式关闭的文件。
    // UnixNativeDispatcher.open 返回整数，构造 FileDescriptor 之前即可使用。
    pub(crate) nio_files: HashMap<i32, std::fs::File>,
    pub(crate) files: HashMap<u32, std::fs::File>,
    pub(crate) archives: HashMap<u32, crate::native::native_zipfile::Archive>,
    pub(crate) zip_streams: HashMap<u32, crate::native::native_zip::Stream>,
    // Unsafe 的堆外地址只在当前 VM 的缓冲区内有效，不能访问宿主指针。
    pub(crate) buffers: std::collections::BTreeMap<u32, Vec<u8>>,
    pub(crate) sockets: HashMap<u32, socket2::Socket>,
    #[cfg(unix)]
    pub(crate) channels: crate::native::native_channel::Channels,
}

// 这里只借用栈和类表。分配快路径不遍历它们。
pub(crate) struct Allocator<'a> {
    heap: &'a mut Heap,
    stack: &'a [StackFrame],
    classes: &'a [Class],
    allow_gc: bool,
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
            classes: &space.classes,
            allow_gc: true,
        }
    }

    // 机器码里的引用可能仍在寄存器里。必须先回到解释器恢复栈帧，才能触发 GC。
    pub(crate) fn jit_alloc<'a>(&'a mut self, space: &'a Metaspace) -> Allocator<'a> {
        Allocator {
            allow_gc: false,
            ..self.alloc(&[], space)
        }
    }

    // 独立使用 Heap 时没有解释器栈和元空间。
    fn standalone(&mut self) -> Allocator<'_> {
        Allocator {
            heap: self,
            stack: &[],
            classes: &[],
            allow_gc: true,
        }
    }

    pub fn create() -> Heap {
        Self::with_limit(DEFAULT_HEAP_SIZE)
    }

    pub fn with_limit(limit: usize) -> Self {
        assert!(limit <= u32::MAX as usize, "Heap address exceeds 32 bits");
        Self {
            memory: vec![0; limit],
            address_map: vec![0],
            order: Vec::new(),
            free_ids: Vec::new(),
            used: 0,
            str_pool: HashMap::new(),
            class_pool: HashMap::new(),
            roots: Roots::default(),
            collector: None,
            collections: 0,
            trace_gc: false,
            unresolved_components: HashMap::new(),
            files: HashMap::new(),
            nio_files: HashMap::new(),
            archives: HashMap::new(),
            zip_streams: HashMap::new(),
            buffers: Default::default(),
            sockets: HashMap::new(),
            #[cfg(unix)]
            channels: Default::default(),
        }
    }

    // 仅在持有 VM 锁、不会移动 Java 对象的机器码调用期间使用。
    pub(crate) fn jit_memory(&mut self) -> *mut u8 {
        self.memory.as_mut_ptr()
    }

    pub fn capacity(&self) -> usize {
        self.memory.len()
    }
    pub fn free_bytes(&self) -> usize {
        self.capacity() - self.used
    }
    pub fn collection_count(&self) -> usize {
        self.collections
    }

    pub(crate) fn register_class(&mut self, class: &Class) {
        let mut offsets = if class.super_class_name.is_empty() {
            Vec::new()
        } else {
            self.roots
                .fields
                .get(&(class.super_class_id as u32))
                .cloned()
                .unwrap_or_default()
        };
        for field in class.field_info.values() {
            if !FieldAccessFlag::Static.is_set(field.access_flag)
                && matches!(
                    field.data_type,
                    DataType::Reference(_) | DataType::Array { .. }
                )
            {
                offsets.push(field.offset);
            }
        }
        self.roots.fields.insert(class.id as u32, offsets);
    }

    pub(crate) fn compact(&mut self, marked: &[bool]) {
        let mut dest = 0;
        let mut count = 0;
        for i in 0..self.order.len() {
            let id = self.order[i];
            let start = self.address_map[id as usize] as usize;
            let end = self
                .order
                .get(i + 1)
                .map_or(self.used, |&next| self.address_map[next as usize] as usize);
            if marked[id as usize] {
                if start != dest {
                    self.memory.copy_within(start..end, dest);
                }
                self.address_map[id as usize] = dest as u32;
                self.order[count] = id;
                count += 1;
                dest += end - start;
            } else {
                self.address_map[id as usize] = u32::MAX;
                self.free_ids.push(id);
            }
        }
        self.order.truncate(count);
        self.memory[dest..self.used].fill(0);
        self.used = dest;
        // 动态 intern 的字符串不由驻留表保活，避免 ID 复用后命中旧对象。
        self.str_pool.retain(|_, id| marked[*id as usize]);
        self.unresolved_components
            .retain(|&id, _| marked[id as usize]);
        self.files.retain(|&id, _| marked[id as usize]);
        self.archives.retain(|&id, _| marked[id as usize]);
        self.zip_streams.retain(|&id, _| marked[id as usize]);
        self.sockets.retain(|&id, _| marked[id as usize]);
        #[cfg(unix)]
        self.channels.collect(marked);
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
        // 移交 Vec 和表的所有权，既不复制整块堆，也不让 GC 线程再申请 Vm 锁。
        let collector = match self.heap.collector.take() {
            Some(worker) => worker,
            None => Collector::start().map_err(|e| {
                JvmError::out_of_memory(
                    self.heap.capacity() as u64,
                    0,
                    format!("Cannot start GC: {e}"),
                )
            })?,
        };
        let roots = scan_current(self.stack, self.classes);
        let heap = std::mem::replace(self.heap, Heap::with_limit(0));
        *self.heap = collector.collect(heap, roots);
        self.heap.collector = Some(collector);
        Ok(())
    }

    // 每次 Full GC 后只剩一段连续的空闲空间。
    fn malloc(&mut self, size: u32) -> Result<usize, Throwable> {
        let bytes = size as usize;
        // allocated() 在刚好用满时也会触发收集，所以这里包含等号。
        if !self.allow_gc && bytes >= self.heap.free_bytes() {
            return Err(JvmError::out_of_memory(
                self.heap.capacity() as u64,
                size as u64,
                "Java heap space",
            )
            .into());
        }
        if bytes > self.heap.free_bytes() && bytes <= self.heap.capacity() {
            self.collect()?;
        }
        if bytes > self.heap.free_bytes() {
            return Err(JvmError::out_of_memory(
                self.heap.capacity() as u64,
                size as u64,
                "Java heap space",
            )
            .into());
        }
        let id = self.heap.free_ids.pop().unwrap_or_else(|| {
            self.heap.address_map.push(0);
            (self.heap.address_map.len() - 1) as u32
        });
        self.heap.address_map[id as usize] = self.heap.used as u32;
        self.heap.order.push(id);
        self.heap.used += bytes;
        Ok(id as usize)
    }

    // 对象头初始化完才能扫描。Native 和多维数组在一条指令中可分配多个对象。
    fn allocated(&mut self, id: usize) -> Result<usize, Throwable> {
        let full = self.heap.used == self.heap.capacity();
        if self.heap.roots.depth != 0 || full {
            self.heap.roots.temporary.push(id as u32);
        }
        if full {
            let result = self.collect();
            if self.heap.roots.depth == 0 {
                self.heap.roots.temporary.pop();
            }
            result?;
        }
        Ok(id)
    }

    pub(crate) fn object(&mut self, class_id: usize) -> Result<usize, Throwable> {
        self.create_object(&self.classes[class_id])
    }

    // 对象头（2个字节，第1位 1） class_id（4个字节）+ 对象数据 + 对齐
    fn create_object(&mut self, class: &Class) -> Result<usize, Throwable> {
        if !self.heap.roots.fields.contains_key(&(class.id as u32)) {
            self.heap.register_class(class);
        }
        let mut size = OBJECT_HEADER_SIZE + class.instance_size;
        // 确保size是8的倍数
        if size < 8 {
            size = 8;
        } else {
            size = size.div_ceil(8) * 8;
        }
        let object_id = self.malloc(size)?;
        let start = self.heap.address_map[object_id] as usize;

        self.heap.memory[start] = OBJECT_FLAG;
        // 设置class_id
        let cid = u8c::split_u32_to_u8(class.id as u32);
        self.heap.memory[start + 2] = cid[0];
        self.heap.memory[start + 3] = cid[1];
        self.heap.memory[start + 4] = cid[2];
        self.heap.memory[start + 5] = cid[3];

        self.allocated(object_id)
    }

    // 只复制实例字段，引用仍然指向原对象，保留新分配的对象头。
    pub(crate) fn clone_instance(&mut self, id: u32, class: &Class) -> Result<usize, Throwable> {
        let copy = self.create_object(class)?;
        let src = (self.heap.address_map[id as usize] + OBJECT_HEADER_SIZE) as usize;
        let dst = (self.heap.address_map[copy] + OBJECT_HEADER_SIZE) as usize;
        self.heap
            .memory
            .copy_within(src..src + class.instance_size as usize, dst);
        Ok(copy)
    }

    fn allocate_array(&mut self, header: u32, len: u32, width: u32) -> Result<usize, Throwable> {
        // 先在 u64 中算出包含对象头和对齐填充的字节数，防止大数组回绕成小分配。
        let bytes = u64::from(header) + u64::from(len) * u64::from(width);
        let aligned = (bytes + 7) & !7;
        let size = u32::try_from(aligned).map_err(|_| {
            JvmError::out_of_memory(
                self.heap.memory.len() as u64,
                aligned,
                "Requested array size exceeds VM limit",
            )
        })?;
        self.malloc(size)
    }

    /**
     * 创建基本类型数组对象
     * 对象头（2个字节，第1位 0,第 2 位 0）+ 数组长度 4 +维度 1个字 + data_type 1个字节 + 数组数据 + 对齐
     */
    pub(crate) fn basic_array(
        &mut self,
        atype: u8,
        len: u32,
        dimension: u8,
    ) -> Result<usize, Throwable> {
        let size = primitive_width(atype);
        let object_id = self.allocate_array(ARRAY_HEADER_SIZE_BASIC, len, size)?;
        let start = self.heap.address_map[object_id] as usize;

        //设置数组长度
        let lena = u8c::split_u32_to_u8(len);
        self.heap.memory[start + 2] = lena[0];
        self.heap.memory[start + 3] = lena[1];
        self.heap.memory[start + 4] = lena[2];
        self.heap.memory[start + 5] = lena[3];

        //设置数组维度
        self.heap.memory[start + 6] = dimension;

        //设置数组类型
        self.heap.memory[start + 7] = atype;

        self.allocated(object_id)
    }

    /**
     * 创建引用类型数组对象
     * 对象头（2个字节，第1位 0,第2位 1 如果atype != 12 第3位为0否则为1）  + 数组长度4个字节 +  维度 1个字节   + class_id 4个字节  + 数组数据 + 对齐
     */
    pub(crate) fn reference_array(
        &mut self,
        class_id: u32,
        len: u32,
        dimension: u8,
        atype: u8,
    ) -> Result<usize, Throwable> {
        let object_id = self.allocate_array(ARRAY_HEADER_SIZE_REFERENCE, len, 4)?;
        let start = self.heap.address_map[object_id] as usize;

        //第二位必须是1 ，用于区分基本类型数组和引用类型数组
        //如果为引用类型数组第3位为1，如果为基本类型的多维数组，第3位为0
        if atype == 12 {
            self.heap.memory[start] = REFERENCE_ARRAY_FLAG;
        } else {
            self.heap.memory[start] = REFERENCE_ARRAY_MULTI_FLAG;
        }

        let lena = u8c::split_u32_to_u8(len);
        self.heap.memory[start + 2] = lena[0];
        self.heap.memory[start + 3] = lena[1];
        self.heap.memory[start + 4] = lena[2];
        self.heap.memory[start + 5] = lena[3];

        self.heap.memory[start + 6] = dimension;

        //如果为基本类型的多维数组这里暂时不设置
        if atype == 12 {
            let cid = u8c::split_u32_to_u8(class_id);
            self.heap.memory[start + 7] = cid[0];
            self.heap.memory[start + 8] = cid[1];
            self.heap.memory[start + 9] = cid[2];
            self.heap.memory[start + 10] = cid[3];
        } else {
            self.heap.memory[start + 7] = atype;
        }

        self.allocated(object_id)
    }
}

impl Heap {
    /**
     * 检查一个对象是否是数组
     */
    pub fn is_array(&self, object_id: usize) -> bool {
        let start = self.address_map[object_id] as usize;
        self.memory[start] & 0b10000000 == 0
    }

    #[inline]
    pub fn get_object_class_id(&self, object_id: usize) -> Result<u32, Throwable> {
        let start = self.address_map[object_id] as usize + 2;
        Ok(u8c::u8s_to_u32(&self.memory[start..start + 4]))
    }

    /**
     * 设置基本类型数组元素
     */
    pub fn put_basic_array_element(&mut self, reference_id: u32, index: usize, value: u64) {
        let start_index = self.address_map[reference_id as usize] as usize;
        let atype = self.memory[start_index + 7];
        let offset = 8;
        if atype == 4 {
            // array_type = DataType::Boolean;
            //1
            self.memory[start_index + offset + index] = value as u8;
        } else if atype == 5 {
            // array_type = DataType::Char;
            //2
            let value = value as u16;
            let array = u8c::split_u16_to_u8(value);
            let index = index * 2;
            self.memory[start_index + offset + index] = array[0];
            self.memory[start_index + offset + index + 1] = array[1];
        } else if atype == 6 {
            // array_type = DataType::Float;
            //4
            let value: u32 = value as u32;
            let array = u8c::split_u32_to_u8(value);
            let index = index * 4;
            self.memory[start_index + offset + index] = array[0];
            self.memory[start_index + offset + index + 1] = array[1];
            self.memory[start_index + offset + index + 2] = array[2];
            self.memory[start_index + offset + index + 3] = array[3];
        } else if atype == 7 {
            //  array_type = DataType::Double;
            // 8
            let array = u8c::split_u64_to_u8(value);
            let index = index * 8;
            self.memory[start_index + offset + index] = array[0];
            self.memory[start_index + offset + index + 1] = array[1];
            self.memory[start_index + offset + index + 2] = array[2];
            self.memory[start_index + offset + index + 3] = array[3];
            self.memory[start_index + offset + index + 4] = array[4];
            self.memory[start_index + offset + index + 5] = array[5];
            self.memory[start_index + offset + index + 6] = array[6];
            self.memory[start_index + offset + index + 7] = array[7];
        } else if atype == 8 {
            //  array_type = DataType::Byte;
            // 1
            self.memory[start_index + offset + index] = value as u8;
        } else if atype == 9 {
            // array_type = DataType::Short;
            // 2
            let value = value as u16;
            let index = index * 2;
            let array = u8c::split_u16_to_u8(value);
            self.memory[start_index + offset + index] = array[0];
            self.memory[start_index + offset + index + 1] = array[1];
        } else if atype == 10 {
            // array_type = DataType::Int;
            // 4
            let value: u32 = value as u32;
            let array = u8c::split_u32_to_u8(value);
            let index = index * 4;
            self.memory[start_index + offset + index] = array[0];
            self.memory[start_index + offset + index + 1] = array[1];
            self.memory[start_index + offset + index + 2] = array[2];
            self.memory[start_index + offset + index + 3] = array[3];
        } else if atype == 11 {
            // array_type = DataType::Long;
            //8
            let array = u8c::split_u64_to_u8(value);
            let index = index * 8;
            self.memory[start_index + offset + index] = array[0];
            self.memory[start_index + offset + index + 1] = array[1];
            self.memory[start_index + offset + index + 2] = array[2];
            self.memory[start_index + offset + index + 3] = array[3];
            self.memory[start_index + offset + index + 4] = array[4];
            self.memory[start_index + offset + index + 5] = array[5];
            self.memory[start_index + offset + index + 6] = array[6];
            self.memory[start_index + offset + index + 7] = array[7];
        } else {
            panic!("wrong atype :{},atype_index:{}", atype, start_index + 2);
        }
    }

    /**
     * 设置引用类型数组元素
     */
    pub fn put_reference_array_element(&mut self, reference_id: u32, index: usize, value: u64) {
        let start_index = self.address_map[reference_id as usize] as usize;
        let offset = 11;
        let value: u32 = value as u32;
        let array = u8c::split_u32_to_u8(value);
        let index = index * 4;
        self.memory[start_index + offset + index] = array[0];
        self.memory[start_index + offset + index + 1] = array[1];
        self.memory[start_index + offset + index + 2] = array[2];
        self.memory[start_index + offset + index + 3] = array[3];
    }

    // arraycopy 已检查类型和下标。copy_within 也能处理同一数组内的重叠区间。
    pub(crate) fn copy_primitive_array(
        &mut self,
        src: u32,
        src_pos: usize,
        dst: u32,
        dst_pos: usize,
        len: usize,
    ) {
        let src = self.address_map[src as usize] as usize;
        let dst = self.address_map[dst as usize] as usize;
        let width = primitive_width(self.memory[src + 7]) as usize;
        let from = src + ARRAY_HEADER_SIZE_BASIC as usize + src_pos * width;
        let to = dst + ARRAY_HEADER_SIZE_BASIC as usize + dst_pos * width;
        self.memory.copy_within(from..from + len * width, to);
    }

    /**
     * 设置数组元素
     */
    pub fn put_array_element(&mut self, reference_id: u32, index: usize, value: u64) {
        let start_index = self.address_map[reference_id as usize] as usize;
        let flag = self.memory[start_index] & 0b01000000;
        if flag == 0 {
            self.put_basic_array_element(reference_id, index, value);
        } else {
            self.put_reference_array_element(reference_id, index, value);
        }
    }

    /**
     * 读取数组元素
     */
    pub fn get_array_element(&self, reference_id: u32, index: usize) -> (u8, Option<u64>) {
        let start_index = self.address_map[reference_id as usize] as usize;
        let flag = self.memory[start_index] & 0b01000000;
        if flag == 0 {
            self.get_basic_array_element(reference_id, index)
        } else {
            (12, self.get_reference_array_element(reference_id, index))
        }
    }

    /**
     * 读取数组长度
     */
    pub fn get_array_length(&self, reference_id: u32) -> u32 {
        let start_index = self.address_map[reference_id as usize] as usize;
        let bytes = [
            self.memory[start_index + 2],
            self.memory[start_index + 3],
            self.memory[start_index + 4],
            self.memory[start_index + 5],
        ];
        u32::from_be_bytes(bytes)
    }

    /**
     * 读取数组的atype,dimension,class_id
     */
    pub fn get_array_info(&self, reference_id: u32) -> (Option<u32>, u8, u8) {
        let start_index = self.address_map[reference_id as usize] as usize;
        //0b01100000 为引用类型数组
        //0b00000000 为基本类型数组
        //0b01000000 基本类型多维数组
        if self.memory[start_index] & 0b00100000 != 0 {
            let cid = [
                self.memory[start_index + 7],
                self.memory[start_index + 8],
                self.memory[start_index + 9],
                self.memory[start_index + 10],
            ];
            (
                Some(u32::from_be_bytes(cid)),
                12,
                self.memory[start_index + 6],
            )
        } else {
            (
                None,
                self.memory[start_index + 7],
                self.memory[start_index + 6],
            )
        }
    }

    // char[] 的每个 UTF-16 码元在堆中按大端存储，不需要转成 Rust 字符串。
    pub(crate) fn char_array(&self, id: u32) -> Option<&[[u8; 2]]> {
        if !self.is_array(id as usize) || self.get_array_info(id) != (None, 5, 1) {
            return None;
        }
        let start = self.address_map[id as usize] as usize + ARRAY_HEADER_SIZE_BASIC as usize;
        let len = self.get_array_length(id) as usize;
        Some(self.memory[start..start + len * 2].as_chunks::<2>().0)
    }

    /**
     * 读取基本类型数组元素
     */
    pub fn get_basic_array_element(&self, reference_id: u32, index: usize) -> (u8, Option<u64>) {
        let start_index = self.address_map[reference_id as usize] as usize;
        let atype = self.memory[start_index + 7];
        let offset = 8;
        match atype {
            4 | 8 => {
                // Boolean or Byte (1 byte)
                let value = self.memory[start_index + offset + index] as u64;
                (atype, Some(value))
            }
            5 | 9 => {
                // Char or Short (2 bytes)
                let start = start_index + offset + index * 2;
                let bytes = [self.memory[start], self.memory[start + 1]];
                let value = u16::from_be_bytes(bytes) as u64;
                (atype, Some(value))
            }
            6 | 10 => {
                // Float or Int (4 bytes)
                let start = start_index + offset + index * 4;
                let bytes = [
                    self.memory[start],
                    self.memory[start + 1],
                    self.memory[start + 2],
                    self.memory[start + 3],
                ];
                let value = u32::from_be_bytes(bytes) as u64;
                (atype, Some(value))
            }
            7 | 11 => {
                // Double or Long (8 bytes)
                let start = start_index + offset + index * 8;
                let bytes = [
                    self.memory[start],
                    self.memory[start + 1],
                    self.memory[start + 2],
                    self.memory[start + 3],
                    self.memory[start + 4],
                    self.memory[start + 5],
                    self.memory[start + 6],
                    self.memory[start + 7],
                ];
                let value = u64::from_be_bytes(bytes);
                (atype, Some(value))
            }
            _ => {
                panic!("wrong atype: {}", atype);
            }
        }
    }

    /**
     * 获取引用类型数组元素（使用大端字节序）
     */
    pub fn get_reference_array_element(&self, reference_id: u32, index: usize) -> Option<u64> {
        let start_index = self.address_map[reference_id as usize] as usize;
        let offset = 11;
        let base_index = start_index + offset + (index * 4);

        // 创建字节数组并读取数据
        let bytes = [
            self.memory[base_index],
            self.memory[base_index + 1],
            self.memory[base_index + 2],
            self.memory[base_index + 3],
        ];

        if bytes == [0, 0, 0, 0] {
            return None;
        }
        // 使用大端字节序转换为u32，再转为u64
        Some(u32::from_be_bytes(bytes) as u64)
    }

    pub fn get_field_i32(&self, reference_id: u32, offset: u32) -> i32 {
        // 参数直接传递值而不是引用，减少解引用开销
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;

        // 直接使用数组索引而不是slice创建，减少中间步骤
        let bytes = [
            self.memory[start_index],
            self.memory[start_index + 1],
            self.memory[start_index + 2],
            self.memory[start_index + 3],
        ];

        i32::from_be_bytes(bytes)
    }

    pub fn get_field_ptr(&self, reference_id: u32, offset: u32) -> Option<u32> {
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        let bytes = [
            self.memory[start_index],
            self.memory[start_index + 1],
            self.memory[start_index + 2],
            self.memory[start_index + 3],
        ];
        if bytes == [0, 0, 0, 0] {
            return None;
        }
        Some(u32::from_be_bytes(bytes))
    }

    pub fn get_field_i8(&self, reference_id: u32, offset: u32) -> i8 {
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        i8::from_be_bytes([self.memory[start_index]])
    }

    pub fn get_field_i16(&self, reference_id: u32, offset: u32) -> i16 {
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        let bytes = [self.memory[start_index], self.memory[start_index + 1]];
        i16::from_be_bytes(bytes)
    }

    pub fn get_field_i64(&self, reference_id: u32, offset: u32) -> i64 {
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        let bytes = [
            self.memory[start_index],
            self.memory[start_index + 1],
            self.memory[start_index + 2],
            self.memory[start_index + 3],
            self.memory[start_index + 4],
            self.memory[start_index + 5],
            self.memory[start_index + 6],
            self.memory[start_index + 7],
        ];
        i64::from_be_bytes(bytes)
    }

    pub fn get_field_f32(&self, reference_id: u32, offset: u32) -> f32 {
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        let bytes = [
            self.memory[start_index],
            self.memory[start_index + 1],
            self.memory[start_index + 2],
            self.memory[start_index + 3],
        ];
        f32::from_be_bytes(bytes)
    }

    pub fn get_field_f64(&self, reference_id: u32, offset: u32) -> f64 {
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        let bytes = [
            self.memory[start_index],
            self.memory[start_index + 1],
            self.memory[start_index + 2],
            self.memory[start_index + 3],
            self.memory[start_index + 4],
            self.memory[start_index + 5],
            self.memory[start_index + 6],
            self.memory[start_index + 7],
        ];
        f64::from_be_bytes(bytes)
    }

    pub fn get_class(&self, reference_id: u32) -> u32 {
        let start_index = (self.address_map[reference_id as usize] + 2) as usize;
        let bytes = [
            self.memory[start_index],
            self.memory[start_index + 1],
            self.memory[start_index + 2],
            self.memory[start_index + 3],
        ];
        u32::from_be_bytes(bytes)
    }

    pub fn put_field_i64(&mut self, reference_id: u32, offset: u32, value: i64) {
        let array = u8c::split_i64_to_u8(value);
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        self.memory[start_index] = array[0];
        self.memory[start_index + 1] = array[1];
        self.memory[start_index + 2] = array[2];
        self.memory[start_index + 3] = array[3];
        self.memory[start_index + 4] = array[4];
        self.memory[start_index + 5] = array[5];
        self.memory[start_index + 6] = array[6];
        self.memory[start_index + 7] = array[7];
    }

    pub fn put_field_i32(&mut self, reference_id: u32, offset: u32, value: i32) {
        let array = u8c::split_i32_to_u8(value);
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        self.memory[start_index] = array[0];
        self.memory[start_index + 1] = array[1];
        self.memory[start_index + 2] = array[2];
        self.memory[start_index + 3] = array[3];
    }

    pub fn put_field_f32(&mut self, reference_id: u32, offset: u32, value: f32) {
        let array = value.to_be_bytes();
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        self.memory[start_index] = array[0];
        self.memory[start_index + 1] = array[1];
        self.memory[start_index + 2] = array[2];
        self.memory[start_index + 3] = array[3];
    }

    pub fn put_field_f64(&mut self, reference_id: u32, offset: u32, value: f64) {
        let array = value.to_be_bytes();
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        self.memory[start_index] = array[0];
        self.memory[start_index + 1] = array[1];
        self.memory[start_index + 2] = array[2];
        self.memory[start_index + 3] = array[3];
        self.memory[start_index + 4] = array[4];
        self.memory[start_index + 5] = array[5];
        self.memory[start_index + 6] = array[6];
        self.memory[start_index + 7] = array[7];
    }

    pub fn put_field_reference(&mut self, reference_id: u32, offset: u32, value: u32) {
        let array = u8c::split_u32_to_u8(value);
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        self.memory[start_index] = array[0];
        self.memory[start_index + 1] = array[1];
        self.memory[start_index + 2] = array[2];
        self.memory[start_index + 3] = array[3];
    }

    pub fn put_field_u32(&mut self, reference_id: u32, offset: u32, value: u32) {
        let array = u8c::split_i32_to_u8(value as i32);
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        self.memory[start_index] = array[0];
        self.memory[start_index + 1] = array[1];
        self.memory[start_index + 2] = array[2];
        self.memory[start_index + 3] = array[3];
    }

    pub fn put_field_i16(&mut self, reference_id: u32, offset: u32, value: i16) {
        let array = u8c::split_i16_to_u8(value);
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        self.memory[start_index] = array[0];
        self.memory[start_index + 1] = array[1];
    }

    pub fn put_field_i8(&mut self, reference_id: u32, offset: u32, value: i8) {
        let start_index = (self.address_map[reference_id as usize] + 6 + offset) as usize;
        self.memory[start_index] = value as u8
    }

    //get_constant_pool_class
    pub fn get_constant_pool_class(&self, class_name: &String) -> Option<&u32> {
        self.class_pool.get(class_name)
    }

    pub fn put_into_class_constant_pool(&mut self, class_name: String, class_object_id: u32) {
        self.class_pool.insert(class_name, class_object_id);
    }

    pub fn get_constant_string_pool(&self, units: &[u16]) -> Option<u32> {
        self.str_pool.get(units).copied()
    }

    // 按原始 UTF-16 码元比较，保留单独的代理项和第一次驻留的对象引用。
    pub fn intern_string(&mut self, units: Vec<u16>, id: u32) -> u32 {
        *self.str_pool.entry(units).or_insert(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert_eq!(heap.order.len(), 1);
        }
        assert_eq!(heap.get_array_length(id as u32), 2);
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
