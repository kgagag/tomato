// JDK 8 的 String.value 是 char[]。只加速不分配对象的操作，
// 遇到 null、越界等情况返回 None，仍由原 Java 方法构造异常和调用栈。
use crate::{
    classfile::class::{Class, MethodInfo},
    common::value::StackFrameValue::{self as Value, Boolean, Int, Reference},
    runtime::heap::Heap,
};

pub(super) fn evaluate(
    method: &MethodInfo,
    args: &[Value],
    class: &Class,
    heap: &mut Heap,
) -> Option<Value> {
    if method.method_name == "<init>" {
        return None;
    }
    let Reference(id) = args[0] else { return None };
    let offset = class.field_info.get("value")?.offset;
    let chars = |obj| heap.char_array(heap.get_field_ptr(obj, offset)?);
    let text = chars(id)?;
    let other = || {
        let Reference(obj) = args[1] else { return None };
        if heap.is_array(obj as usize) || heap.get_class(obj) != method.class_id {
            return None;
        }
        chars(obj)
    };
    let from = || args.get(2).map_or(Some(0), |v| v.int_value());
    let result = match (method.method_name.as_str(), method.descriptor.as_str()) {
        ("length", "()I") => Int(text.len as i32),
        ("isEmpty", "()Z") => Boolean(text.len == 0),
        ("charAt", "(I)C") => Int(text.get(args[1].int_value()? as usize)? as i32),
        ("equals", "(Ljava/lang/Object;)Z") => {
            let right = other()?;
            Boolean(text.len == right.len && text.iter().eq(right.iter()))
        }
        ("compareTo", "(Ljava/lang/String;)I") => {
            let right = other()?;
            for (a, b) in text.iter().zip(right.iter()) {
                if a != b {
                    return Some(Int(i32::from(a) - i32::from(b)));
                }
            }
            Int(text.len as i32 - right.len as i32)
        }
        ("startsWith", "(Ljava/lang/String;)Z" | "(Ljava/lang/String;I)Z") => {
            Boolean(text.starts_at(from()? as usize, other()?))
        }
        ("endsWith", "(Ljava/lang/String;)Z") => {
            let suffix = other()?;
            Boolean(suffix.len <= text.len && text.starts_at(text.len - suffix.len, suffix))
        }
        ("indexOf", "(Ljava/lang/String;)I" | "(Ljava/lang/String;I)I") => {
            let pattern = other()?;
            if text.len.saturating_mul(pattern.len) > 4 * 1024 * 1024 {
                return None;
            }
            let start = (from()?.max(0) as usize).min(text.len);
            let found = (start..=text.len).find(|&i| text.starts_at(i, pattern));
            Int(found.map_or(-1, |i| i as i32))
        }
        ("indexOf", "(I)I" | "(II)I") => {
            let unit = u16::try_from(args[1].int_value()?).ok()?;
            let found = (from()?.max(0) as usize..text.len).find(|&i| text.get(i) == Some(unit));
            Int(found.map_or(-1, |i| i as i32))
        }
        // 只处理无需改动的 ASCII 串，保留原对象。真正的大小写映射由 JDK 按 Locale 处理。
        ("toLowerCase" | "toUpperCase", "(Ljava/util/Locale;)Ljava/lang/String;") => {
            let lower = method.method_name == "toLowerCase";
            if args[1] == Value::Null
                || text.iter().any(|unit| {
                    let ch = unit as u8;
                    unit > 127
                        || if lower {
                            ch.is_ascii_uppercase()
                        } else {
                            ch.is_ascii_lowercase()
                        }
                })
            {
                return None;
            }
            Reference(id)
        }
        ("replace", "(CC)Ljava/lang/String;") => {
            let old = u16::try_from(args[1].int_value()?).ok()?;
            if text.iter().any(|unit| unit == old) {
                return None;
            }
            Reference(id)
        }
        ("hashCode", "()I") => {
            let hash = class.field_info.get("hash")?.offset;
            let mut h = heap.get_field_i32(id, hash);
            if h == 0 && text.len != 0 {
                for unit in text.iter() {
                    h = h.wrapping_mul(31).wrapping_add(i32::from(unit));
                }
                heap.put_field_i32(id, hash, h);
            }
            Int(h)
        }
        _ => return None,
    };
    Some(result)
}
