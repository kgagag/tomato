// JDK 8 的 String.value 是 char[]。只加速不分配对象的操作，
// 遇到 null、越界等情况返回 None，仍由原 Java 方法构造异常和调用栈。
use crate::{
    classfile::class::{Class, MethodInfo},
    common::value::StackFrameValue::{self as Value, Boolean, Int, Reference},
    runtime::heap::Heap,
};

fn index_of(text: &[[u8; 2]], pattern: &[[u8; 2]], from: i32) -> Value {
    let start = (from.max(0) as usize).min(text.len());
    if pattern.is_empty() {
        return Int(start as i32);
    }
    let found = text[start..]
        .windows(pattern.len())
        .position(|w| w == pattern);
    Int(found.map_or(-1, |i| (start + i) as i32))
}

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
        ("length", "()I") => Int(text.len() as i32),
        ("isEmpty", "()Z") => Boolean(text.is_empty()),
        ("charAt", "(I)C") => {
            Int(u16::from_be_bytes(*text.get(args[1].int_value()? as usize)?) as i32)
        }
        ("equals", "(Ljava/lang/Object;)Z") => Boolean(text == other()?),
        ("compareTo", "(Ljava/lang/String;)I") => {
            let right = other()?;
            for (&a, &b) in text.iter().zip(right) {
                if a != b {
                    return Some(Int(
                        i32::from(u16::from_be_bytes(a)) - i32::from(u16::from_be_bytes(b))
                    ));
                }
            }
            Int(text.len() as i32 - right.len() as i32)
        }
        ("startsWith", "(Ljava/lang/String;)Z" | "(Ljava/lang/String;I)Z") => {
            let prefix = other()?;
            Boolean(
                text.get(from()? as usize..)
                    .is_some_and(|s| s.starts_with(prefix)),
            )
        }
        ("endsWith", "(Ljava/lang/String;)Z") => Boolean(text.ends_with(other()?)),
        ("indexOf", "(Ljava/lang/String;)I" | "(Ljava/lang/String;I)I") => {
            let pattern = other()?;
            // 避免长串的最坏情况匹配长时间占用 VM 锁。
            if text.len().saturating_mul(pattern.len()) > 4 * 1024 * 1024 {
                return None;
            }
            index_of(text, pattern, from()?)
        }
        ("indexOf", "(I)I" | "(II)I") => {
            // 补充字符需要匹配代理对，交给 JDK 处理。
            let unit = u16::try_from(args[1].int_value()?).ok()?;
            index_of(text, &[unit.to_be_bytes()], from()?)
        }
        // 只处理无需改动的 ASCII 串，保留原对象。真正的大小写映射由 JDK 按 Locale 处理。
        ("toLowerCase" | "toUpperCase", "(Ljava/util/Locale;)Ljava/lang/String;") => {
            let lower = method.method_name == "toLowerCase";
            if args[1] == Value::Null
                || text.iter().any(|&[hi, ch]| {
                    hi != 0
                        || !ch.is_ascii()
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
            if text.contains(&old.to_be_bytes()) {
                return None;
            }
            Reference(id)
        }
        ("hashCode", "()I") => {
            let hash = class.field_info.get("hash")?.offset;
            let mut h = heap.get_field_i32(id, hash);
            if h == 0 && !text.is_empty() {
                for &unit in text {
                    h = h
                        .wrapping_mul(31)
                        .wrapping_add(i32::from(u16::from_be_bytes(unit)));
                }
                heap.put_field_i32(id, hash, h);
            }
            Int(h)
        }
        _ => return None,
    };
    Some(result)
}
