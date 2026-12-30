use super::*;
pub(super) fn local_method(
    class: &Class,
    index: usize,
) -> Option<&crate::classfile::class::MethodInfo> {
    let pool = &class.constant_pool;
    let Cp::Methodref(owner, sig) = pool.get(index)? else {
        return None;
    };
    if class.is_interface() || class.class_name_at(*owner)? != &class.class_name {
        return None;
    }
    let Cp::NameAndType(name, desc) = pool.get(*sig as usize)? else {
        return None;
    };
    let (Cp::Utf8(name), Cp::Utf8(desc)) = (pool.get(*name as usize)?, pool.get(*desc as usize)?)
    else {
        return None;
    };
    class
        .method_info
        .iter()
        .find(|m| &m.method_name == name && &m.descriptor == desc)
}

// 未执行过的 invokevirtual 也可能调用本类声明的方法。只在编译时使用这个候选，
// 不写回解释器缓存。receiver 仍逐次检查实际类型，传入子类时交回解释器分派。
pub(super) fn local_virtual(class: &Class, index: usize) -> Option<ParameterLayout> {
    let method = local_method(class, index)?;
    let name = &method.method_name;
    let desc = &method.descriptor;
    if name.starts_with('<')
        || [
            MethodAccessFlag::Static,
            MethodAccessFlag::Private,
            MethodAccessFlag::Abstract,
            MethodAccessFlag::Native,
        ]
        .iter()
        .any(|flag| flag.is_set(method.access_flag))
    {
        return None;
    }
    let mut layout = crate::interpreter::instructions::opcode_invoke::parameter_layout(desc)?;
    let target = MethodIndex {
        class_id: class.id as u32,
        method_id: method.method_id,
    };
    layout.last_call = Some((InvocationKind::Virtual, target.class_id, target));
    Some(layout)
}
