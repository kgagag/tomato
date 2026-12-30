use super::*;
// 仅查询已经加载且可访问的类型。数组的访问权限取决于最内层元素。
pub(in crate::jit) fn component(
    classes: &crate::runtime::classes::Classes,
    caller: &Class,
    index: u16,
) -> Option<(u32, u8, u8)> {
    let name = caller.class_name_at(index)?;
    let (rank, atype, element) = if name.starts_with('[') {
        crate::interpreter::instructions::opcode_array::array_type(name)?
    } else {
        (0, 12, Some(name.as_str()))
    };
    let id = if let Some(element) = element {
        let class = if matches!(caller.loader, Loader::User(_)) {
            &classes[*classes.cache(caller.id).resolved_types.get(element)?]
        } else {
            classes
                .iter()
                .find(|c| c.loader.namespace() == 0 && c.class_name == element)?
        };
        crate::interpreter::instructions::access::check_class(caller, class).ok()?;
        class.id as u32
    } else {
        0
    };
    Some((id, rank, atype))
}

// 只嵌入 GC 保活的类镜像和字面量。查询依赖和真正编译使用同一套检查。
pub(in crate::jit) fn literal(
    classes: &crate::runtime::classes::Classes,
    heap: &Heap,
    caller: &Class,
    index: u16,
) -> Option<u32> {
    match caller.constant_pool.get(index as usize)? {
        Cp::Class(_) => {
            let name = caller.class_name_at(index)?;
            let (id, _, atype) = component(classes, caller, index)?;
            let loader = if atype == 12 {
                classes[id as usize].loader
            } else {
                Loader::Bootstrap
            };
            heap.class_mirror(loader, name)
        }
        Cp::String(text) => {
            let Cp::Utf8(text) = caller.constant_pool.get(*text as usize)? else {
                return None;
            };
            let id = heap.get_constant_string_pool(&text.encode_utf16().collect::<Vec<_>>())?;
            heap.roots
                .world
                .literals
                .lock()
                .unwrap()
                .contains(&id)
                .then_some(id)
        }
        _ => None,
    }
}

pub(super) fn constant(
    f: &mut Function,
    ins: &Instruction,
    caller: &Class,
    program: &Program,
) -> Option<Reg> {
    let pool = &caller.constant_pool;
    let heap = program.heap;
    let op = ins.op;
    let mut k = Int;
    let v = match op {
        0x01 => {
            k = Ref;
            f.iconst(I32, 0)
        }
        0x02..=0x08 => f.iconst(I32, op as i64 - 3),
        0x09 | 0x0a => {
            k = Long;
            f.iconst(I64, (op - 9) as i64)
        }
        0x0b..=0x0d => {
            k = Float;
            f.f32const((op - 11) as f32)
        }
        0x0e..=0x0f => {
            k = Double;
            f.f64const((op - 14) as f64)
        }
        0x10 | 0x11 => f.iconst(I32, ins.arg as i64),
        _ => match (op, pool.get(ins.arg as usize)?) {
            (0x12 | 0x13, Cp::Integer(x)) => f.iconst(I32, *x as i64),
            (0x12 | 0x13, Cp::Class(_) | Cp::String(_)) => {
                let id = literal(program.classes, heap, caller, ins.arg as u16)?;
                k = Ref;
                f.iconst(I32, id as i64)
            }
            (0x12 | 0x13, Cp::Float(x)) => {
                k = Float;
                f.f32const(*x)
            }
            (0x14, Cp::Long(x)) => {
                k = Long;
                f.iconst(I64, *x)
            }
            (0x14, Cp::Double(x)) => {
                k = Double;
                f.f64const(*x)
            }
            _ => return None,
        },
    };
    Some(Reg(k, v))
}
