use crate::{
    classfile::class::MethodAccessFlag,
    classloader::class_loader::{init_class, init_class_id},
    common::{
        error::{Exception, JvmError, Throwable},
        stack_frame::{push_stack_frame, StackFrame},
        value::StackFrameValue::{self, Null, Reference},
    },
    interpreter::instructions::{
        opcode_field::read_value,
        opcode_invoke::{select_default_method, select_override},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

fn invalid() -> Exception {
    Exception::IllegalArgumentException("Invalid reflective argument".into())
}

fn reference(value: StackFrameValue) -> Result<u32, Throwable> {
    match value {
        Reference(id) => Ok(id),
        _ => Err(invalid().into()),
    }
}

pub(super) fn class_name(mirror: u32, heap: &Heap, space: &Metaspace) -> Result<String, Throwable> {
    if let Some(name) = heap.mirror_name(mirror) {
        return Ok(name.to_string());
    }
    let class = &space.classes[space.class_id("java/lang/Class")];
    let name = heap
        .get_field_ptr(mirror, class.field_info["name"].offset)
        .ok_or_else(invalid)?;
    Ok(String::from_utf16_lossy(&java::string_units(name, heap, space)?).replace('.', "/"))
}

pub(super) fn resolve_mirror(
    mirror: u32,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<usize, Throwable> {
    if let Some(id) = space.mirror_class(mirror, heap) {
        return Ok(id);
    }
    let name = class_name(mirror, heap, space)?;
    let loader = heap.mirror_loader(mirror);
    crate::classloader::loader::resolve(loader, &name, stack, heap, space)
}

// slot 是声明类中原始字段表或方法表的序号，不能按接收者的同名字段查找。
pub(super) fn member(id: u32, heap: &Heap, space: &Metaspace) -> Result<(usize, usize), Throwable> {
    let fields = &space.classes[heap.get_object_class_id(id as usize)? as usize].field_info;
    let owner = heap
        .get_field_ptr(id, fields["clazz"].offset)
        .ok_or_else(invalid)?;
    let slot = heap.get_field_i32(id, fields["slot"].offset);
    Ok((
        space.mirror_class(owner, heap).ok_or_else(invalid)?,
        slot as usize,
    ))
}

// 反射和 AccessController 都在原 Java 栈上调用目标，允许回调正常阻塞、抛异常。
#[derive(Debug)]
pub(crate) enum Callback {
    Reflect(u8),
    Privileged,
}

impl Callback {
    pub(crate) fn wrap(
        self,
        cause: u32,
        stack: &mut Vec<StackFrame>,
        heap: &mut Heap,
        space: &mut Metaspace,
    ) -> Result<u32, Throwable> {
        let (owner, field) = match self {
            Self::Reflect(_) => ("java/lang/reflect/InvocationTargetException", "target"),
            Self::Privileged => {
                let class = heap.get_object_class_id(cause as usize)? as usize;
                let name = &space.classes[class].class_name;
                if name == "java/lang/RuntimeException"
                    || space.is_subclass_of(class, "java/lang/RuntimeException")
                    || (name != "java/lang/Exception"
                        && !space.is_subclass_of(class, "java/lang/Exception"))
                {
                    return Ok(cause);
                }
                ("java/security/PrivilegedActionException", "exception")
            }
        };
        heap.roots.temporary.push(cause);
        let class = init_class(&owner.into(), stack, heap, space)?.id;
        let id = heap.alloc(stack, space).object(class)? as u32;
        heap.put_field_reference(id, space.classes[class].field_info[field].offset, cause);
        super::native_throwable::capture(id, stack, heap, space, false)?;
        Ok(id)
    }
}

const WRAPPERS: [(u8, &str); 8] = [
    (b'Z', "java/lang/Boolean"),
    (b'B', "java/lang/Byte"),
    (b'C', "java/lang/Character"),
    (b'S', "java/lang/Short"),
    (b'I', "java/lang/Integer"),
    (b'J', "java/lang/Long"),
    (b'F', "java/lang/Float"),
    (b'D', "java/lang/Double"),
];

pub(crate) fn box_result(
    ty: u8,
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let Some(&(_, wrapper)) = WRAPPERS.iter().find(|&&(code, _)| code == ty) else {
        return Ok(());
    };
    let wrapper = wrapper.to_owned();
    init_class(&wrapper, stack, heap, space)?;
    let desc = format!("({})L{wrapper};", ty as char);
    let method = space
        .get_method_from_pool(&wrapper, "valueOf", &desc)
        .ok_or_else(invalid)?;
    push_stack_frame(stack, method)
}

pub(super) fn unbox(
    value: StackFrameValue,
    target: u8,
    heap: &Heap,
    space: &Metaspace,
) -> Result<StackFrameValue, Throwable> {
    let id = reference(value)?;
    if heap.is_array(id as usize) {
        return Err(invalid().into());
    }
    let class = &space.classes[heap.get_object_class_id(id as usize)? as usize];
    let &(source, _) = WRAPPERS
        .iter()
        .find(|&&(_, name)| name == class.class_name)
        .ok_or_else(invalid)?;
    let field = &class.field_info["value"];
    let value = read_value(heap, id, field.offset, &field.data_type);
    widen(value, source, target)
}

// Java 允许从 byte 到 short，但 char 只能拓宽到 int 及更宽的数值类型。
pub(super) fn widen(
    value: StackFrameValue,
    source: u8,
    target: u8,
) -> Result<StackFrameValue, Throwable> {
    use StackFrameValue::*;
    if source == target {
        return Ok(value);
    }
    match (source, target, value) {
        (b'B', b'S', v) => Ok(Short(v.int_value().ok_or_else(invalid)? as i16)),
        (b'B' | b'C' | b'S' | b'I', _, v) => {
            let n = v.int_value().ok_or_else(invalid)?;
            match target {
                b'I' => Ok(Int(n)),
                b'J' => Ok(Long(n.into())),
                b'F' => Ok(Float(n as f32)),
                b'D' => Ok(Double(n.into())),
                _ => Err(invalid().into()),
            }
        }
        (b'J', b'F', Long(n)) => Ok(Float(n as f32)),
        (b'J', b'D', Long(n)) => Ok(Double(n as f64)),
        (b'F', b'D', Float(n)) => Ok(Double(n.into())),
        _ => Err(invalid().into()),
    }
}

pub fn call(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    constructor: bool,
) -> Result<(), Throwable> {
    use crate::interpreter::instructions::opcode_instanceof::matches_in;
    let frame = stack.last_mut().unwrap();
    let args = frame.pop_reference()?;
    let mut receiver = if constructor {
        Null
    } else {
        frame.pop_reference()?
    };
    let (owner, slot) = member(reference(frame.pop_reference()?)?, heap, space)?;
    let class = &space.classes[owner];
    let name = class.class_name.clone();
    let mut method = class.method_info.get(slot).ok_or_else(invalid)?.clone();
    let is_static = MethodAccessFlag::Static.is_set(method.access_flag);
    let mut receiver_class = None;
    if constructor || is_static {
        init_class_id(owner, stack, heap, space)?;
        if constructor {
            receiver = Reference(heap.alloc(stack, space).object(owner)? as u32);
        }
    } else {
        let Reference(id) = receiver else {
            return Err(Exception::null_pointer("Null receiver").into());
        };
        if !matches_in(id, &name, space.classes[owner].loader, heap, space)? {
            return Err(invalid().into());
        }
        if !heap.is_array(id as usize) {
            receiver_class = Some(heap.get_object_class_id(id as usize)? as usize);
        }
    }
    let (params, result) = super::native_reflect::signature(&method.descriptor)?;
    let count = match args {
        Reference(a) => heap.get_array_length(a) as usize,
        _ => 0,
    };
    if params.len() != count {
        return Err(invalid().into());
    }
    let frame = stack.last_mut().unwrap();
    // 构造器和 void 方法不会压入返回值，预先放好 Java 调用者要取的对象。
    if result == "void" {
        frame
            .op_stack
            .push(if constructor { receiver } else { Null });
    }
    if !is_static {
        frame.op_stack.push(receiver);
    }
    for (i, ty) in params.iter().enumerate() {
        let arg = heap
            .get_reference_array_element(reference(args)?, i)
            .map_or(Null, |id| Reference(id as u32));
        let value = if let Some(code) = primitive_code(ty) {
            unbox(arg, code, heap, space)?
        } else {
            if let Reference(id) = arg {
                if !matches_in(id, ty, space.classes[owner].loader, heap, space)? {
                    return Err(invalid().into());
                }
            }
            arg
        };
        frame.op_stack.push(value);
    }
    // 接收者和参数校验错误直接抛出，目标方法的分派和执行错误都要包装。
    frame.callback = Some(Callback::Reflect(primitive_code(&result).unwrap_or(b'L')));
    if let Some(actual) = receiver_class {
        let target = select_override(space, actual, &method);
        // 类和父类都没有实现时，反射拿到的接口声明仍可能被子接口覆盖。
        method = if space.classes[target.class_id as usize].is_interface() {
            let index = select_default_method(
                actual,
                &method.method_name,
                &method.descriptor,
                stack,
                heap,
                space,
            )?;
            space.method_at(index)
        } else {
            target
        }
        .clone();
    }
    if MethodAccessFlag::Abstract.is_set(method.access_flag) {
        return Err(JvmError::AbstractMethodError {
            class_name: name,
            method_name: method.method_name.clone(),
            message: "Abstract method".into(),
        }
        .into());
    }
    if MethodAccessFlag::Native.is_set(method.access_flag) {
        super::native::run_native(&method, stack, heap, space)
    } else {
        push_stack_frame(stack, &method)
    }
}

fn mirror_descriptor(id: u32, heap: &Heap, space: &Metaspace) -> Result<String, Throwable> {
    let name = class_name(id, heap, space)?;
    Ok(match name.as_str() {
        "void" => "V".into(),
        s if s.starts_with('[') => name,
        _ => match primitive_code(&name) {
            Some(code) => (code as char).to_string(),
            None => format!("L{name};"),
        },
    })
}

// Java 8 的 MemberName 会把查找失败的 NoSuchMethodError 转成 NoSuchMethodException。
pub(super) fn resolve_handle(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    frame.pop_reference()?; // caller
    let member = reference(frame.pop_reference()?)?;
    let fields = &space.classes[heap.get_object_class_id(member as usize)? as usize].field_info;
    let kind = (heap.get_field_i32(member, fields["flags"].offset) >> 24) & 0xf;
    if matches!(kind, 5 | 9) {
        // REF_invokeVirtual / REF_invokeInterface
        let field = |key: &str| {
            heap.get_field_ptr(member, fields[key].offset)
                .ok_or_else(invalid)
        };
        let mirror = field("clazz")?;
        let owner = class_name(mirror, heap, space)?;
        let name = String::from_utf16_lossy(&java::string_units(field("name")?, heap, space)?);
        let ty = field("type")?;
        let class = &space.classes[heap.get_object_class_id(ty as usize)? as usize];
        if class.class_name == "java/lang/invoke/MethodType" && !owner.starts_with('[') {
            let types = &class.field_info;
            let params = heap
                .get_field_ptr(ty, types["ptypes"].offset)
                .ok_or_else(invalid)?;
            let result = heap
                .get_field_ptr(ty, types["rtype"].offset)
                .ok_or_else(invalid)?;
            let mut descriptor = String::from("(");
            for i in 0..heap.get_array_length(params) as usize {
                let param = heap
                    .get_reference_array_element(params, i)
                    .ok_or_else(invalid)?;
                descriptor.push_str(&mirror_descriptor(param as u32, heap, space)?);
            }
            descriptor.push(')');
            descriptor.push_str(&mirror_descriptor(result, heap, space)?);
            let owner = resolve_mirror(mirror, stack, heap, space)?;
            crate::interpreter::instructions::opcode_invoke::resolve_interface_method(
                owner,
                &name,
                &descriptor,
                stack,
                heap,
                space,
            )?;
        }
    }
    // 找到目标后还需要访问检查和可调用的句柄，不能直接返回未解析的 MemberName。
    Err(Exception::UnsupportedOperationException("Method handle creation".into()).into())
}

fn primitive_code(name: &str) -> Option<u8> {
    Some(match name {
        "boolean" => b'Z',
        "byte" => b'B',
        "char" => b'C',
        "short" => b'S',
        "int" => b'I',
        "long" => b'J',
        "float" => b'F',
        "double" => b'D',
        _ => return None,
    })
}
