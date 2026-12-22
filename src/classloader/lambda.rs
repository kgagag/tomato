//! Java 8 LambdaMetafactory。以 x -> x + n 为例，生成一个普通的接口实现类，
//! 字段 arg$0 保存 n，接口方法加载 arg$0 和 x 后调用 javac 生成的 lambda$... 方法。
use super::class_loader::parse_field_descriptor;
use crate::{
    classfile::class::{
        AttributeInfo, Class, CodeAttribute, ConstantPoolInfo as Cp, FieldAccessFlag, FieldInfo,
        MethodAccessFlag, MethodInfo,
    },
    common::{
        error::{JvmError, Throwable},
        value::StackFrameValue,
    },
    runtime::metaspace::Metaspace,
};

fn error(message: impl Into<String>) -> Throwable {
    JvmError::BootstrapMethodError {
        method_name: "invokedynamic".into(),
        cause: None,
        message: message.into(),
    }
    .into()
}

fn invalid() -> Throwable {
    error("Invalid LambdaMetafactory arguments")
}

fn utf8(class: &Class, index: u16) -> Result<&str, Throwable> {
    match class.constant_pool.get(index as usize) {
        Some(Cp::Utf8(value)) => Ok(value),
        _ => Err(invalid()),
    }
}

fn name_and_type(class: &Class, index: u16) -> Result<(&str, &str), Throwable> {
    let Some(Cp::NameAndType(name, desc)) = class.constant_pool.get(index as usize) else {
        return Err(invalid());
    };
    Ok((utf8(class, *name)?, utf8(class, *desc)?))
}

fn method_type(class: &Class, index: u16) -> Result<&str, Throwable> {
    match class.constant_pool.get(index as usize) {
        Some(Cp::MethodType(desc)) => utf8(class, *desc),
        _ => Err(invalid()),
    }
}

struct Handle<'a> {
    kind: u8,
    owner: &'a str,
    name: &'a str,
    desc: &'a str,
    interface: bool,
}

fn handle(class: &Class, index: u16) -> Result<Handle<'_>, Throwable> {
    let pool = &class.constant_pool;
    let Some(&Cp::MethodHandle(kind, reference)) = pool.get(index as usize) else {
        return Err(invalid());
    };
    let (owner, signature, interface) = match pool.get(reference as usize) {
        Some(&Cp::Methodref(owner, sig)) => (owner, sig, false),
        Some(&Cp::InterfaceMethodref(owner, sig)) => (owner, sig, true),
        _ => return Err(invalid()),
    };
    let (name, desc) = name_and_type(class, signature)?;
    let owner = class.class_name_at(owner).ok_or_else(invalid)?;
    Ok(Handle {
        kind,
        owner,
        name,
        desc,
        interface,
    })
}

// 保留原始描述符，生成转发方法时需要知道槽宽、强转类型和返回指令。
fn signature(desc: &str) -> Result<(Vec<&str>, &str), Throwable> {
    let mut rest = desc.strip_prefix('(').ok_or_else(invalid)?;
    let mut args = Vec::new();
    loop {
        let result = rest.starts_with(')');
        if result {
            rest = &rest[1..];
            if rest == "V" {
                return Ok((args, rest));
            }
        }
        let base = rest.trim_start_matches('[');
        if rest.len() - base.len() > 255 {
            return Err(invalid());
        }
        let width = match base.as_bytes().first() {
            Some(b'L') => base.find(';').filter(|&i| i > 1).ok_or_else(invalid)? + 1,
            Some(b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z') => 1,
            _ => return Err(invalid()),
        };
        let len = rest.len() - base.len() + width;
        if result {
            return if len == rest.len() {
                Ok((args, rest))
            } else {
                Err(invalid())
            };
        }
        if args.len() >= 255 {
            return Err(invalid());
        }
        args.push(&rest[..len]);
        rest = &rest[len..];
    }
}

pub(crate) fn link(caller: &Class, index: u16, space: &Metaspace) -> Result<Class, Throwable> {
    let Some(&Cp::InvokeDynamic(bootstrap, signature_index)) =
        caller.constant_pool.get(index as usize)
    else {
        return Err(JvmError::class_format(
            &caller.class_name,
            "Expected CONSTANT_InvokeDynamic",
            None,
        )
        .into());
    };
    let (name, factory) = name_and_type(caller, signature_index)?;
    let method = caller
        .attribute_info
        .iter()
        .find_map(|attr| match attr {
            AttributeInfo::BootstrapMethods(methods) => methods.get(bootstrap as usize),
            _ => None,
        })
        .ok_or_else(|| error("Missing bootstrap method"))?;
    let bsm = handle(caller, method.handle)?;
    if bsm.kind != 6
        || bsm.owner != "java/lang/invoke/LambdaMetafactory"
        || !matches!(bsm.name, "metafactory" | "altMetafactory")
    {
        return Err(error(format!(
            "Unsupported bootstrap: {}.{}",
            bsm.owner, bsm.name
        )));
    }
    let expected = match bsm.name {
        "metafactory" => concat!(
            "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;",
            "Ljava/lang/invoke/MethodType;Ljava/lang/invoke/MethodHandle;Ljava/lang/invoke/MethodType;)",
            "Ljava/lang/invoke/CallSite;"
        ),
        _ => concat!(
            "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/invoke/MethodType;",
            "[Ljava/lang/Object;)Ljava/lang/invoke/CallSite;"
        ),
    };
    if bsm.desc != expected || bsm.interface || name.starts_with('<') {
        return Err(invalid());
    }
    let [sam, target, instantiated, extra @ ..] = method.arguments.as_slice() else {
        return Err(invalid());
    };
    let target = handle(caller, *target)?;
    if (target.kind == 8) != (target.name == "<init>") || target.name == "<clinit>" {
        return Err(invalid());
    }
    let instantiated = method_type(caller, *instantiated)?;
    let (captures, interface) = signature(factory)?;
    let interface = interface
        .strip_prefix('L')
        .and_then(|s| s.strip_suffix(';'))
        .ok_or_else(invalid)?;
    let mut interfaces = vec![interface];
    let mut methods = vec![method_type(caller, *sam)?];

    // altMetafactory 还可以指定 Serializable、标记接口和桥接方法。
    let mut extra = extra.iter();
    if bsm.name == "altMetafactory" {
        let count =
            |i: Option<&u16>| match caller.constant_pool.get(*i.ok_or_else(invalid)? as usize) {
                Some(Cp::Integer(n)) if *n >= 0 => Ok(*n),
                _ => Err(invalid()),
            };
        let flags = count(extra.next())?;
        if flags & !7 != 0 {
            return Err(invalid());
        }
        if flags & 1 != 0 {
            interfaces.push("java/io/Serializable");
        }
        if flags & 2 != 0 {
            for _ in 0..count(extra.next())? {
                let i = *extra.next().ok_or_else(invalid)?;
                interfaces.push(caller.class_name_at(i).ok_or_else(invalid)?);
            }
        }
        if flags & 4 != 0 {
            for _ in 0..count(extra.next())? {
                methods.push(method_type(caller, *extra.next().ok_or_else(invalid)?)?);
            }
        }
    }
    if extra.next().is_some() {
        return Err(invalid());
    }

    let object = &space.classes[*space
        .class_map
        .read()
        .unwrap()
        .get("java/lang/Object")
        .ok_or_else(invalid)?];
    let mut class = Class::new();
    let mut suffix = space.classes.len();
    loop {
        class.class_name = format!("{}$$Lambda${suffix}", caller.class_name);
        if !space
            .class_map
            .read()
            .unwrap()
            .contains_key(&class.class_name)
        {
            break;
        }
        suffix += 1;
    }
    class.major_version = 52;
    class.lambda_host = Some(caller.id);
    const LAMBDA_FLAGS: u16 = 0x1030; // ACC_SYNTHETIC | ACC_FINAL | ACC_SUPER
    class.access_flags = LAMBDA_FLAGS;
    class.super_class_name = object.class_name.clone();
    class.super_class_id = object.id;
    class.instance_size = object.instance_size;
    class.wide_offsets.clone_from(&object.wide_offsets);
    class.constant_pool.push(Cp::Utf8(String::new())); // 常量池从 1 开始
    let mut builder = Builder {
        class,
        code: Vec::new(),
    };
    builder.class.this_class = builder.class_ref(&builder.class.class_name.clone())?;
    builder.class.super_class = builder.class_ref("java/lang/Object")?;
    for interface in interfaces {
        let index = builder.class_ref(interface)?;
        builder.class.interfaces.push(index);
    }
    for (i, desc) in captures.iter().enumerate() {
        builder.capture(i, desc)?;
    }
    for desc in methods {
        builder.forward(name, desc, instantiated, &target, &captures)?;
    }
    let mut class = builder.class;
    class.interface_count = class.interfaces.len() as u16;
    class.fields_count = class.field_info.len() as u16;
    class.methods_count = class.method_info.len() as u16;
    class.constant_pool_count = class.constant_pool.len() as u16;
    Ok(class)
}

struct Builder {
    class: Class,
    code: Vec<u8>,
}

impl Builder {
    fn add(&mut self, item: Cp) -> Result<u16, Throwable> {
        let index = self.class.constant_pool.len();
        if index >= u16::MAX as usize {
            return Err(invalid());
        }
        self.class.constant_pool.push(item);
        Ok(index as u16)
    }

    fn class_ref(&mut self, name: &str) -> Result<u16, Throwable> {
        let i = self.add(Cp::Utf8(name.into()))?;
        self.add(Cp::Class(i))
    }

    fn emit(&mut self, opcode: u8, index: u16) {
        self.code.push(opcode);
        self.code.extend(index.to_be_bytes());
    }

    fn capture(&mut self, i: usize, desc: &str) -> Result<(), Throwable> {
        let name = format!("arg${i}");
        let field = FieldInfo {
            access_flag: FieldAccessFlag::Private as u16 | FieldAccessFlag::Final as u16,
            name_index: self.add(Cp::Utf8(name.clone()))?,
            descriptor_index: self.add(Cp::Utf8(desc.into()))?,
            attribute_count: 0,
            attributes: Vec::new(),
            field_name: name.clone(),
            class_name: self.class.class_name.clone(),
            value: std::sync::Arc::new(std::sync::Mutex::new(StackFrameValue::Null)),
            descriptor: desc.into(),
            data_type: parse_field_descriptor(desc)?,
            field_index: 0,
            offset: 0,
        };
        self.class.field_info.insert(name, field);
        Ok(())
    }

    fn call(
        &mut self,
        opcode: u8,
        interface: bool,
        owner: &str,
        name: &str,
        desc: &str,
    ) -> Result<(), Throwable> {
        let class = self.class_ref(owner)?;
        let name = self.add(Cp::Utf8(name.into()))?;
        let descriptor = self.add(Cp::Utf8(desc.into()))?;
        let sig = self.add(Cp::NameAndType(name, descriptor))?;
        let index = self.add(if interface {
            Cp::InterfaceMethodref(class, sig)
        } else {
            Cp::Methodref(class, sig)
        })?;
        self.emit(opcode, index);
        if opcode == 0xb9 {
            let (params, _) = signature(desc)?;
            let count = 1 + params.iter().map(|ty| slots(ty)).sum::<usize>();
            self.code
                .extend([u8::try_from(count).map_err(|_| invalid())?, 0]);
        }
        Ok(())
    }

    // 原始接口签名 -> 实例化后的签名 -> 目标方法签名。例如 Function<Object, Object>
    // 转发到 int twice(int) 时需要 checkcast Integer、intValue 和 Integer.valueOf。
    fn forward(
        &mut self,
        name: &str,
        desc: &str,
        instantiated: &str,
        target: &Handle,
        captures: &[&str],
    ) -> Result<(), Throwable> {
        let (params, ret) = signature(desc)?;
        let (typed, typed_ret) = signature(instantiated)?;
        let (mut args, mut result) = signature(target.desc)?;
        let receiver = format!("L{};", target.owner);
        let opcode = match target.kind {
            5 => 0xb6, // invokevirtual
            6 => 0xb8, // invokestatic
            7 => 0xb7, // invokespecial
            8 if target.name == "<init>" && result == "V" => {
                let class = self.class_ref(target.owner)?;
                self.emit(0xbb, class); // new
                self.code.push(0x59); // dup，构造后留下对象引用
                result = &receiver;
                0xb7
            }
            9 if target.interface => 0xb9,
            _ => return Err(invalid()),
        };
        if matches!(target.kind, 5 | 7 | 9) {
            args.insert(0, &receiver);
        }
        if args.len() != captures.len() + params.len() || params.len() != typed.len() {
            return Err(invalid());
        }

        // 先取出创建 Lambda 时的捕获值，再加载本次接口调用传入的参数。
        for (i, &ty) in captures.iter().enumerate() {
            let field = &self.class.field_info[&format!("arg${i}")];
            let sig = self.add(Cp::NameAndType(field.name_index, field.descriptor_index))?;
            let field = self.add(Cp::Fieldref(self.class.this_class, sig))?;
            self.code.push(0x2a); // aload_0
            self.emit(0xb4, field); // getfield
            self.adapt(ty, args[i])?;
        }
        let mut local = 1;
        for (i, &ty) in params.iter().enumerate() {
            let load = match ty {
                "J" => 0x16,
                "F" => 0x17,
                "D" => 0x18,
                _ if is_ref(ty) => 0x19,
                _ => 0x15,
            };
            self.code
                .extend([load, u8::try_from(local).map_err(|_| invalid())?]);
            local += slots(ty);
            self.adapt(ty, typed[i])?;
            self.adapt(typed[i], args[captures.len() + i])?;
        }
        self.call(
            opcode,
            target.interface,
            target.owner,
            target.name,
            target.desc,
        )?;
        self.adapt(result, typed_ret)?;
        self.adapt(typed_ret, ret)?;
        self.code.push(match ret {
            "V" => 0xb1,
            "J" => 0xad,
            "F" => 0xae,
            "D" => 0xaf,
            _ if is_ref(ret) => 0xb0,
            _ => 0xac,
        });

        let code = std::mem::take(&mut self.code);
        let max_stack = (args.len() * 2 + 4) as u16;
        let attr = CodeAttribute::new(max_stack, local as u16, code.len() as u32, code, 0, vec![]);
        let method = MethodInfo {
            access_flag: MethodAccessFlag::Public as u16,
            name_index: self.add(Cp::Utf8(name.into()))?,
            descriptor_index: self.add(Cp::Utf8(desc.into()))?,
            attributes_count: 1,
            attributes: vec![AttributeInfo::Code(attr)],
            param: vec![],
            class_name: String::new(),
            method_id: 0,
            class_id: 0,
            method_name: String::new(),
            descriptor: String::new(),
        };
        self.class.method_info.push(method);
        Ok(())
    }

    fn adapt(&mut self, from: &str, to: &str) -> Result<(), Throwable> {
        if from == to {
            return Ok(());
        }
        if from == "V" {
            return Err(invalid());
        }
        if to == "V" {
            self.code.push(if slots(from) == 2 { 0x58 } else { 0x57 });
        } else if is_ref(from) && is_ref(to) {
            if to != "Ljava/lang/Object;" {
                let name = to
                    .strip_prefix('L')
                    .and_then(|s| s.strip_suffix(';'))
                    .unwrap_or(to);
                let index = self.class_ref(name)?;
                self.emit(0xc0, index); // checkcast
            }
        } else if is_ref(to) {
            let (owner, _) = wrapper(from)?;
            self.call(0xb8, false, owner, "valueOf", &format!("({from})L{owner};"))?;
            self.adapt(&format!("L{owner};"), to)?;
        } else if is_ref(from) {
            // 例如 Integer -> long 要先拆箱为 int，再执行 i2l。
            let primitive = match from {
                "Ljava/lang/Byte;" => "B",
                "Ljava/lang/Short;" => "S",
                "Ljava/lang/Character;" => "C",
                "Ljava/lang/Integer;" => "I",
                "Ljava/lang/Long;" => "J",
                "Ljava/lang/Float;" => "F",
                "Ljava/lang/Double;" => "D",
                "Ljava/lang/Boolean;" => "Z",
                _ => to,
            };
            let (owner, method) = wrapper(primitive)?;
            self.adapt(from, &format!("L{owner};"))?;
            self.call(0xb6, false, owner, method, &format!("(){primitive}"))?;
            self.adapt(primitive, to)?;
        } else {
            self.code.push(match (from, to) {
                ("B", "S") | ("B" | "S" | "C", "I") => return Ok(()),
                ("B" | "S" | "C" | "I", "J") => 0x85,
                ("B" | "S" | "C" | "I", "F") => 0x86,
                ("B" | "S" | "C" | "I", "D") => 0x87,
                ("J", "F") => 0x89,
                ("J", "D") => 0x8a,
                ("F", "D") => 0x8d,
                _ => return Err(invalid()),
            });
        }
        Ok(())
    }
}

fn slots(ty: &str) -> usize {
    if matches!(ty, "J" | "D") {
        2
    } else {
        1
    }
}

fn is_ref(ty: &str) -> bool {
    ty.starts_with('L') || ty.starts_with('[')
}

fn wrapper(ty: &str) -> Result<(&'static str, &'static str), Throwable> {
    Ok(match ty {
        "Z" => ("java/lang/Boolean", "booleanValue"),
        "B" => ("java/lang/Byte", "byteValue"),
        "C" => ("java/lang/Character", "charValue"),
        "S" => ("java/lang/Short", "shortValue"),
        "I" => ("java/lang/Integer", "intValue"),
        "J" => ("java/lang/Long", "longValue"),
        "F" => ("java/lang/Float", "floatValue"),
        "D" => ("java/lang/Double", "doubleValue"),
        _ => return Err(invalid()),
    })
}
