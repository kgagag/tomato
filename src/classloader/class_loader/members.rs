use super::*;
pub fn parse_method_field(
    class: &mut Class,
    method_info_map: &mut HashMap<String, MethodIndex>,
) -> Result<(), Throwable> {
    // 验证完全部方法再写入方法表，避免类解析失败后留下部分方法。
    for (slot, method) in class.method_info.iter_mut().enumerate() {
        let name = utf8(&class.constant_pool, method.name_index, &class.class_name)?;
        let descriptor = utf8(
            &class.constant_pool,
            method.descriptor_index,
            &class.class_name,
        )?;
        method.param = parse_descriptor(descriptor).ok_or_else(|| {
            JvmError::class_format(&class.class_name, "Invalid method descriptor", None)
        })?;
        // 只为真正需要执行 finalize 的类登记对象。Object 和 Enum 的空实现不入队。
        if name == "finalize"
            && descriptor == "()V"
            && !MethodAccessFlag::Static.is_set(method.access_flag)
            && !MethodAccessFlag::Private.is_set(method.access_flag)
        {
            class.has_finalizer = !method
                .attributes
                .iter()
                .any(|a| matches!(a, AttributeInfo::Code(c) if c.body.code.as_slice() == [0xb1]));
        }
        // 实例方法的 this 占一槽，long 和 double 各占两槽。
        let mut slots = usize::from(!MethodAccessFlag::Static.is_set(method.access_flag));
        for param in &method.param {
            slots += if matches!(param, DataType::Long | DataType::Double) {
                2
            } else {
                1
            };
        }
        if method
            .attributes
            .iter()
            .any(|a| matches!(a, AttributeInfo::Code(c) if usize::from(c.max_locals) < slots))
        {
            return Err(JvmError::class_format(
                &class.class_name,
                "Not enough local slots for arguments",
                None,
            )
            .into());
        }
        method.class_id = class.id as u32;
        method.method_id = slot as u16;
        // Native 和抽象方法没有 Code，仍然需要名称和描述符。
        let body = method
            .attributes
            .iter_mut()
            .find_map(|a| match a {
                AttributeInfo::Code(code) => Some(&mut code.body),
                _ => None,
            })
            .unwrap_or(&mut method.body);
        let info = std::sync::Arc::make_mut(body);
        info.class_name = class.class_name.clone();
        info.method_name = name.to_owned();
        info.descriptor = descriptor.to_owned();
        method.body = body.clone();
    }

    // 声明顺序和反射编号保持不变，只有实例内的存放位置按宽度排列。
    let mut groups: [std::collections::VecDeque<&mut FieldInfo>; 4] = Default::default();
    for (index, (_, field)) in class.field_info.iter_mut().enumerate() {
        field.field_index = index as u16;

        let (value, width): (_, u32) = match &field.data_type {
            DataType::Array { .. } | DataType::Reference(_) => (StackFrameValue::Null, 4),
            DataType::Byte => (StackFrameValue::Byte(0), 1),
            DataType::Char => (StackFrameValue::Char(0), 2),
            DataType::Double => (StackFrameValue::Double(0.0), 8),
            DataType::Float => (StackFrameValue::Float(0.0), 4),
            DataType::Int => (StackFrameValue::Int(0), 4),
            DataType::Long => (StackFrameValue::Long(0), 8),
            DataType::Short => (StackFrameValue::Short(0), 2),
            DataType::Boolean => (StackFrameValue::Boolean(false), 1),
            DataType::Unknown => {
                return Err(
                    JvmError::class_format(&class.class_name, "Invalid field type", None).into(),
                );
            }
        };
        *field.value.lock().unwrap() = value;
        if !FieldAccessFlag::Static.is_set(field.access_flag) {
            groups[width.trailing_zeros() as usize].push_back(field);
        }
    }
    // 从父类末尾接着放。优先选当前位置能对齐的最宽字段，空隙先让小字段填。
    let mut field_offset = OBJECT_HEADER_SIZE + class.instance_size;
    while let Some(smallest) = groups.iter().position(|g| !g.is_empty()) {
        field_offset = field_offset.next_multiple_of(1 << smallest);
        let mut group = (field_offset.trailing_zeros() as usize).min(3);
        while groups[group].is_empty() {
            group -= 1;
        }
        let field = groups[group].pop_front().unwrap();
        field.offset = field_offset - OBJECT_HEADER_SIZE;
        let width = 1 << group;
        if width == 8 {
            class.wide_offsets.push(field.offset);
        }
        field_offset += width;
    }
    class.instance_size = field_offset - OBJECT_HEADER_SIZE;
    for method in &class.method_info {
        let key = format!("{}.{}.{}", class.id, method.method_name, method.descriptor);
        let index = MethodIndex {
            class_id: method.class_id,
            method_id: method.method_id,
        };
        method_info_map.insert(key, index);
    }
    Ok(())
}

pub(super) fn read_u16(cursor: &mut Cursor<Vec<u8>>, name: &str) -> Result<u16, JvmError> {
    cursor.read_u16::<BigEndian>().map_err(|_| {
        JvmError::class_format(name, "Truncated class file", Some(cursor.position() as u32))
    })
}

pub(in crate::classloader) fn utf8<'a>(
    pool: &'a [ConstantPoolInfo],
    index: u16,
    name: &str,
) -> Result<&'a str, JvmError> {
    match pool.get(index as usize) {
        Some(ConstantPoolInfo::Utf8(text)) if index != 0 => Ok(text),
        _ => Err(JvmError::class_format(
            name,
            "Invalid UTF-8 constant index",
            None,
        )),
    }
}

pub fn get_field(
    pool: &[ConstantPoolInfo],
    count: u16,
    cursor: &mut Cursor<Vec<u8>>,
    class_name: &str,
) -> Result<LinkedHashMap<String, FieldInfo>, Throwable> {
    let mut fields = LinkedHashMap::new();
    for _ in 0..count {
        let access_flag = read_u16(cursor, class_name)?;
        if FieldAccessFlag::Final.is_set(access_flag)
            && FieldAccessFlag::Volatile.is_set(access_flag)
        {
            return Err(JvmError::class_format(
                class_name,
                "Field cannot be both final and volatile",
                Some(cursor.position() as u32 - 2),
            )
            .into());
        }
        let name_index = read_u16(cursor, class_name)?;
        let descriptor_index = read_u16(cursor, class_name)?;
        let attribute_count = read_u16(cursor, class_name)?;
        let name = utf8(pool, name_index, class_name)?;
        let descriptor = utf8(pool, descriptor_index, class_name)?;
        let field = FieldInfo {
            access_flag,
            name_index,
            descriptor_index,
            attribute_count,
            attributes: get_attribute(pool, attribute_count, cursor)?,
            value: std::sync::Arc::new(crate::classfile::static_value::StaticValue::new(
                StackFrameValue::Null,
            )),
            field_name: name.to_owned(),
            data_type: parse_field_descriptor(descriptor)?,
            descriptor: descriptor.to_owned(),
            field_index: 0,
            offset: 0,
            class_name: class_name.to_owned(),
        };
        fields.insert(name.to_owned(), field);
    }
    Ok(fields)
}

pub(super) fn get_method(
    pool: &[ConstantPoolInfo],
    count: u16,
    cursor: &mut Cursor<Vec<u8>>,
    class_name: &str,
) -> Result<Vec<MethodInfo>, Throwable> {
    let remaining = cursor
        .get_ref()
        .len()
        .saturating_sub(cursor.position() as usize);
    let mut methods = Vec::with_capacity(usize::from(count).min(remaining / 8));
    for _ in 0..count {
        let access_flag = read_u16(cursor, class_name)?;
        let name_index = read_u16(cursor, class_name)?;
        let descriptor_index = read_u16(cursor, class_name)?;
        let attributes_count = read_u16(cursor, class_name)?;
        let attributes = get_attribute(pool, attributes_count, cursor)?;
        let code_count = attributes
            .iter()
            .filter(|a| matches!(a, AttributeInfo::Code(_)))
            .count();
        let needs_code = !MethodAccessFlag::Native.is_set(access_flag)
            && !MethodAccessFlag::Abstract.is_set(access_flag);
        if code_count != usize::from(needs_code) {
            return Err(JvmError::class_format(
                class_name,
                "Invalid number of Code attributes",
                None,
            )
            .into());
        }
        methods.push(MethodInfo {
            access_flag,
            name_index,
            descriptor_index,
            attributes_count,
            attributes,
            param: Vec::new(),
            body: Default::default(),
            method_id: 0,
            class_id: 0,
        });
    }
    Ok(methods)
}

// 在 Code 属性自己的边界内读取，不能借用后一个属性的字节。
pub(super) fn read_code(
    mut data: &[u8],
    pool: &[ConstantPoolInfo],
) -> Result<CodeAttribute, Throwable> {
    let invalid = || JvmError::class_format("class", "Invalid Code attribute", None);
    let max_stack = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
    let max_locals = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
    let length = data.read_u32::<BigEndian>().map_err(|_| invalid())?;
    if !(1..=65535).contains(&length) {
        return Err(invalid().into());
    }
    let bytes = data.get(..length as usize).ok_or_else(invalid)?;
    data = &data[bytes.len()..];
    let count = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
    let mut handlers = Vec::new();
    for _ in 0..count {
        let start = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
        let end = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
        let handler = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
        let catch = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
        if start >= end
            || u32::from(end) > length
            || u32::from(handler) >= length
            || (catch != 0 && !matches!(pool.get(catch as usize), Some(ConstantPoolInfo::Class(_))))
        {
            return Err(invalid().into());
        }
        handlers.push(ExceptionTable::new(start, end, handler, catch));
    }
    let mut code = CodeAttribute::new(
        max_stack,
        max_locals,
        length,
        bytes.to_vec(),
        count,
        handlers,
    );
    code_attributes(data, pool, &mut code)?;
    Ok(code)
}

pub(super) fn code_attributes(
    mut data: &[u8],
    pool: &[ConstantPoolInfo],
    code: &mut CodeAttribute,
) -> Result<(), Throwable> {
    let invalid = || JvmError::class_format("class", "Invalid Code attribute", None);
    let count = data.read_u16::<BigEndian>().map_err(|_| invalid())?;
    let lines = &mut code.line_numbers;
    for _ in 0..count {
        let index = data.read_u16::<BigEndian>().map_err(|_| invalid())? as usize;
        let len = data.read_u32::<BigEndian>().map_err(|_| invalid())? as usize;
        let mut body = data.get(..len).ok_or_else(invalid)?;
        data = &data[len..];
        let attr = utf8(pool, index as u16, "class")?;
        if attr == "StackMapTable" {
            if code.stack_map.is_some() {
                return Err(invalid().into());
            }
            code.stack_map = Some(body.to_vec());
        } else if attr == "LineNumberTable" {
            let n = body.read_u16::<BigEndian>().map_err(|_| invalid())?;
            for _ in 0..n {
                let pc = body.read_u16::<BigEndian>().map_err(|_| invalid())?;
                let line = body.read_u16::<BigEndian>().map_err(|_| invalid())?;
                lines.push((pc, line));
            }
            if !body.is_empty() {
                return Err(invalid().into());
            }
        }
    }
    if !data.is_empty() {
        return Err(invalid().into());
    }
    lines.sort_unstable_by_key(|&(pc, _)| pc);
    Ok(())
}

// 每一项包含引导方法的 MethodHandle 索引及其静态参数的常量池索引。
pub(super) fn bootstrap_methods(bytes: &[u8]) -> Result<AttributeInfo, Throwable> {
    let invalid = || JvmError::class_format("class", "Invalid BootstrapMethods", None);
    let mut data = bytes;
    let mut next = || data.read_u16::<BigEndian>().map_err(|_| invalid());
    let mut methods = Vec::new();
    for _ in 0..next()? {
        let handle = next()?;
        let mut arguments = Vec::new();
        for _ in 0..next()? {
            arguments.push(next()?);
        }
        methods.push(BootstrapMethod { handle, arguments });
    }
    if !data.is_empty() {
        return Err(invalid().into());
    }
    Ok(AttributeInfo::BootstrapMethods(methods))
}

pub fn get_attribute(
    constant_pool: &[ConstantPoolInfo],
    cnt: u16,
    cursor: &mut Cursor<Vec<u8>>,
) -> Result<Vec<AttributeInfo>, Throwable> {
    let remaining = cursor
        .get_ref()
        .len()
        .saturating_sub(cursor.position() as usize);
    let mut ans: Vec<AttributeInfo> = Vec::with_capacity(usize::from(cnt).min(remaining / 6));
    for _i in 0..cnt {
        let invalid = || JvmError::class_format("class", "Invalid attribute", None);
        let attribute_name_index = cursor.read_u16::<BigEndian>().map_err(|_| invalid())?;
        let attribute_length = cursor.read_u32::<BigEndian>().map_err(|_| invalid())?;
        if cursor.position() + u64::from(attribute_length) > cursor.get_ref().len() as u64 {
            return Err(invalid().into());
        }
        let mut attr_info = vec![0; attribute_length as usize];
        cursor.read_exact(&mut attr_info).map_err(|_| invalid())?;
        let attr_name = utf8(constant_pool, attribute_name_index, "class")?;
        if matches!(
            attr_name,
            "InnerClasses"
                | "EnclosingMethod"
                | "Signature"
                | "RuntimeVisibleAnnotations"
                | "RuntimeVisibleTypeAnnotations"
                | "RuntimeVisibleParameterAnnotations"
                | "AnnotationDefault"
                | "MethodParameters"
        ) {
            ans.push(AttributeInfo::Reflection(attr_name.to_owned(), attr_info));
        } else if attr_name == "ConstantValue" {
            if attr_info.len() != 2
                || ans
                    .iter()
                    .any(|a| matches!(a, AttributeInfo::ConstantValue(_)))
            {
                return Err(invalid().into());
            }
            ans.push(AttributeInfo::ConstantValue(u16::from_be_bytes([
                attr_info[0],
                attr_info[1],
            ])));
        } else if attr_name == "BootstrapMethods" {
            if ans
                .iter()
                .any(|a| matches!(a, AttributeInfo::BootstrapMethods(_)))
            {
                return Err(invalid().into());
            }
            ans.push(bootstrap_methods(&attr_info)?);
        } else if attr_name == "SourceFile" {
            if attr_info.len() != 2 {
                return Err(
                    JvmError::class_format("class", "Invalid SourceFile length", None).into(),
                );
            }
            let idx = u8s_to_u16(&attr_info) as usize;
            let Some(ConstantPoolInfo::Utf8(name)) = constant_pool.get(idx) else {
                return Err(
                    JvmError::class_format("class", "Invalid SourceFile index", None).into(),
                );
            };
            ans.push(AttributeInfo::SourceFile(name.clone()));
        } else if attr_name == "Exceptions" {
            // throws 声明使用 CONSTANT_Class 索引，与 Code 内的异常处理表相互独立。
            if attr_info.len() < 2
                || attr_info.len() != 2 + 2 * u8s_to_u16(&attr_info[..2]) as usize
            {
                return Err(
                    JvmError::class_format("class", "Invalid Exceptions length", None).into(),
                );
            }
            let indices = attr_info[2..].chunks_exact(2).map(u8s_to_u16).collect();
            ans.push(AttributeInfo::Exceptions(indices));
        } else if attr_name == "Code" {
            ans.push(AttributeInfo::Code(read_code(&attr_info, constant_pool)?));
        }
    }
    ans.shrink_to_fit();
    Ok(ans)
}
