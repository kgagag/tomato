use super::*;
pub(super) fn read_constant(
    reader: &mut impl Read,
    major_version: u16,
) -> io::Result<ConstantPoolInfo> {
    use ConstantPoolInfo as Cp;
    let tag = reader.read_u8()?;
    Ok(match tag {
        1 => {
            let length = reader.read_u16::<BigEndian>()?;
            let mut bytes = vec![0; length as usize];
            reader.read_exact(&mut bytes)?;
            let text = u8c::decode_java_mutf8(&bytes, major_version).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "Invalid modified UTF-8")
            })?;
            Cp::Utf8(text)
        }
        3 => Cp::Integer(reader.read_i32::<BigEndian>()?),
        4 => Cp::Float(reader.read_f32::<BigEndian>()?),
        5 => Cp::Long(reader.read_i64::<BigEndian>()?),
        6 => Cp::Double(reader.read_f64::<BigEndian>()?),
        7 => Cp::Class(reader.read_u16::<BigEndian>()?),
        8 => Cp::String(reader.read_u16::<BigEndian>()?),
        9 => Cp::Fieldref(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        10 => Cp::Methodref(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        11 => Cp::InterfaceMethodref(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        12 => Cp::NameAndType(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        15 => Cp::MethodHandle(reader.read_u8()?, reader.read_u16::<BigEndian>()?),
        16 => Cp::MethodType(reader.read_u16::<BigEndian>()?),
        18 => Cp::InvokeDynamic(
            reader.read_u16::<BigEndian>()?,
            reader.read_u16::<BigEndian>()?,
        ),
        19 => Cp::Module(reader.read_u16::<BigEndian>()?),
        20 => Cp::Package(reader.read_u16::<BigEndian>()?),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unknown constant pool tag",
            ))
        }
    })
}

pub(super) fn read_constant_pool_info(
    count: u16,
    major_version: u16,
    reader: &mut Cursor<Vec<u8>>,
    name: &str,
) -> Result<Vec<ConstantPoolInfo>, Throwable> {
    use ConstantPoolInfo as Cp;
    if count == 0 {
        return Err(JvmError::class_format(name, "Empty constant pool", Some(8)).into());
    }
    // 索引 0 和 long/double 后面的槽不可引用。
    let remaining = reader
        .get_ref()
        .len()
        .saturating_sub(reader.position() as usize);
    let mut pool = Vec::with_capacity(usize::from(count).min(remaining / 3 + 1));
    pool.push(Cp::Unusable);
    while pool.len() < usize::from(count) {
        let entry = read_constant(reader, major_version).map_err(|e| {
            JvmError::class_format(
                name,
                format!("Invalid constant pool entry: {e}"),
                Some(reader.position() as u32),
            )
        })?;
        let wide = matches!(entry, Cp::Long(_) | Cp::Double(_));
        pool.push(entry);
        if wide {
            if pool.len() == usize::from(count) {
                return Err(
                    JvmError::class_format(name, "Missing wide constant slot", None).into(),
                );
            }
            pool.push(Cp::Unusable);
        }
    }
    // 允许向后引用，因此要等常量池读完再检查索引和目标类型。
    let at = |index: u16| pool.get(usize::from(index));
    for entry in &pool {
        let valid = match *entry {
            Cp::Class(i) | Cp::String(i) | Cp::MethodType(i) | Cp::Module(i) | Cp::Package(i) => {
                matches!(at(i), Some(Cp::Utf8(_)))
            }
            Cp::NameAndType(n, d) => {
                matches!(at(n), Some(Cp::Utf8(_))) && matches!(at(d), Some(Cp::Utf8(_)))
            }
            Cp::Fieldref(owner, sig)
            | Cp::Methodref(owner, sig)
            | Cp::InterfaceMethodref(owner, sig) => {
                matches!(at(owner), Some(Cp::Class(_)))
                    && matches!(at(sig), Some(Cp::NameAndType(..)))
            }
            Cp::InvokeDynamic(_, sig) => matches!(at(sig), Some(Cp::NameAndType(..))),
            Cp::MethodHandle(kind, i) => match kind {
                1..=4 => matches!(at(i), Some(Cp::Fieldref(..))),
                5 | 8 => matches!(at(i), Some(Cp::Methodref(..))),
                6 | 7 => matches!(at(i), Some(Cp::Methodref(..) | Cp::InterfaceMethodref(..))),
                9 => matches!(at(i), Some(Cp::InterfaceMethodref(..))),
                _ => false,
            },
            _ => true,
        };
        if !valid {
            return Err(
                JvmError::class_format(name, "Invalid constant pool reference", None).into(),
            );
        }
    }
    Ok(pool)
}
