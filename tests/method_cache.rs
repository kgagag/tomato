use std::sync::Arc;
use tomato::{
    classfile::class::{
        AttributeInfo, Class, CodeAttribute, ConstantPoolInfo as Cp, InitState, MethodAccessFlag,
        MethodInfo,
    },
    classloader::class_loader::parse_method_field,
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Long, Reference},
    },
    interpreter::instructions::opcode_invoke::{invokespecial, invokestatic, invokevirtual},
    runtime::vm::Vm,
};

#[test]
fn repeated_call_uses_cached_location_but_still_checks_initialization() {
    let mut vm = Vm::create();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    let mut class = Class::new();
    class.class_name = "java/lang/System".into();
    class.init.finish(InitState::Initialized);
    class.constant_pool = vec![
        Cp::Integer(0),
        Cp::Methodref(2, 4),
        Cp::Class(3),
        Cp::Utf8(class.class_name.clone()),
        Cp::NameAndType(5, 6),
        Cp::Utf8("nanoTime".into()),
        Cp::Utf8("()J".into()),
    ];
    class.method_info.push(MethodInfo {
        access_flag: MethodAccessFlag::Native as u16 | MethodAccessFlag::Static as u16,
        name_index: 5,
        descriptor_index: 6,
        attributes_count: 0,
        attributes: vec![],
        param: vec![],
        method_id: 0,
        class_id: 0,
        body: Arc::default(),
    });
    parse_method_field(&mut class, &mut space.method_area.write().unwrap()).unwrap();
    space
        .class_map
        .write()
        .unwrap()
        .insert(class.class_name.clone(), 0);
    let mut stack = vec![StackFrame::new(
        0,
        4,
        0,
        vec![0xb8, 0, 1, 0xb8, 0, 1, 0xb8, 0, 1],
        "test".into(),
        "()V".into(),
        class.class_name.clone(),
    )];
    space.classes.push(class);

    invokestatic(&mut stack, heap, space).unwrap();
    // 移除字符串索引后，另一条引用同一常量池项的指令仍能找到这个方法。
    space.method_area.write().unwrap().clear();
    invokestatic(&mut stack, heap, space).unwrap();
    assert!(matches!(stack[0].op_stack.as_slice(), [Long(_), Long(_)]));

    space.classes[0].init.finish(InitState::Failed);
    assert!(matches!(
        invokestatic(&mut stack, heap, space),
        Err(Throwable::Error(JvmError::NoClassDefFoundError { .. }))
    ));
    assert_eq!(stack[0].pc, 6);
}

fn parent_and_child() -> Vm {
    let mut vm = Vm::create();
    let space = &mut vm.metaspace;
    for name in ["Parent", "Child"] {
        let mut class = Class::new();
        class.id = space.classes.len();
        class.class_name = name.into();
        if name == "Child" {
            class.super_class_name = "Parent".into();
            class.super_class_id = 0;
        }
        class.constant_pool = vec![
            Cp::Integer(0),
            Cp::Methodref(2, 4),
            Cp::Class(3),
            Cp::Utf8("Parent".into()),
            Cp::NameAndType(5, 6),
            Cp::Utf8("run".into()),
            Cp::Utf8("()V".into()),
        ];
        let code = CodeAttribute::new(1, 1, 1, vec![0xb1], 0, vec![]);
        class.method_info.push(MethodInfo {
            access_flag: MethodAccessFlag::Public as u16,
            name_index: 5,
            descriptor_index: 6,
            attributes_count: 1,
            attributes: vec![AttributeInfo::Code(code)],
            param: vec![],
            method_id: 0,
            class_id: 0,
            body: Arc::default(),
        });
        parse_method_field(&mut class, &mut space.method_area.write().unwrap()).unwrap();
        space
            .class_map
            .write()
            .unwrap()
            .insert(name.into(), class.id);
        space.classes.push(class);
    }
    vm
}

#[test]
fn method_and_frames_share_names_and_bytecode() {
    let vm = parent_and_child();
    for class in vm.metaspace.classes.iter() {
        let method = &class.method_info[0];
        let frame = tomato::common::stack_frame::create_stack_frame(method).unwrap();
        assert!(Arc::ptr_eq(&method.body, &frame.body));
        assert_eq!(frame.class_name, class.class_name);
        assert_eq!(frame.method_name, "run");
        assert_eq!(frame.descriptor, "()V");
        assert_eq!(frame.code, [0xb1]);
    }
}

#[test]
fn invokespecial_starts_at_the_direct_parent_even_when_the_reference_names_an_ancestor() {
    let mut vm = parent_and_child();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    // Grandchild extends Child extends Parent，常量池 #1 仍指向 Parent.run()。
    let mut caller = Class::new();
    caller.id = 2;
    caller.class_name = "Grandchild".into();
    caller.super_class_id = 1;
    caller.super_class_name = "Child".into();
    caller.constant_pool = space.classes[1].constant_pool.clone();
    space
        .class_map
        .write()
        .unwrap()
        .insert(caller.class_name.clone(), caller.id);
    space.classes.push(caller);

    let object = Reference(heap.create_object(&space.classes[2]).unwrap() as u32);
    let mut stack = vec![StackFrame::new(
        2,
        1,
        1,
        vec![0xb7, 0, 1, 0xb7, 0, 1],
        "test".into(),
        "()V".into(),
        "Grandchild".into(),
    )];
    for _ in 0..2 {
        stack[0].op_stack.push(object);
        invokespecial(&mut stack, heap, space).unwrap();
        assert_eq!(stack.pop().unwrap().class_name, "Child");
    }
}

#[test]
fn same_reference_dispatches_super_and_virtual_calls_separately() {
    let mut vm = parent_and_child();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    let mut stack = vec![StackFrame::new(
        1,
        1,
        0,
        vec![0xb6, 0, 1, 0xb7, 0, 1, 0xb6, 0, 1],
        "test".into(),
        "()V".into(),
        "Child".into(),
    )];
    let child = Reference(heap.create_object(&space.classes[1]).unwrap() as u32);
    stack[0].op_stack.push(child);
    invokevirtual(&mut stack, heap, space).unwrap();
    assert_eq!(stack.pop().unwrap().class_name, "Child");

    stack[0].op_stack.push(child);
    invokespecial(&mut stack, heap, space).unwrap();
    assert_eq!(stack.pop().unwrap().class_name, "Parent");

    stack[0].op_stack.push(child);
    invokevirtual(&mut stack, heap, space).unwrap();
    assert_eq!(stack.pop().unwrap().class_name, "Child");
}

#[test]
fn cached_override_shares_code_but_keeps_each_frames_state() {
    let mut vm = parent_and_child();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    let mut stack = vec![StackFrame::new(
        0,
        1,
        0,
        vec![0xb6, 0, 1, 0xb6, 0, 1],
        "test".into(),
        "()V".into(),
        "Parent".into(),
    )];
    let first = Reference(heap.create_object(&space.classes[1]).unwrap() as u32);
    let second = Reference(heap.create_object(&space.classes[1]).unwrap() as u32);
    stack[0].op_stack.push(first);
    invokevirtual(&mut stack, heap, space).unwrap();
    let mut previous = stack.pop().unwrap();
    previous.op_stack.push(Int(42));
    previous.pc = 1;

    // 如果只缓存 Parent.run 的声明，这次会找不到 Child.run 的实现。
    space.method_area.write().unwrap().clear();
    stack[0].op_stack.push(second);
    invokevirtual(&mut stack, heap, space).unwrap();
    let current = &stack[1];
    assert!(Arc::ptr_eq(&previous.body, &current.body));
    assert_eq!(current.class_name, "Child");
    assert_eq!(previous.local[0], first);
    assert_eq!(current.local[0], second);
    assert_eq!(current.pc, 0);
    assert!(current.op_stack.is_empty());
}

#[test]
fn cached_static_call_still_checks_reference_arguments() {
    let mut vm = parent_and_child();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    let parent = &mut space.classes[0];
    parent.init.finish(InitState::Initialized);
    parent.constant_pool[6] = Cp::Utf8("([I)V".into());
    parent.method_info[0].access_flag |= MethodAccessFlag::Static as u16;
    let mut methods = std::collections::HashMap::new();
    parse_method_field(parent, &mut methods).unwrap();
    space.method_area.write().unwrap().extend(methods);
    let mut stack = vec![StackFrame::new(
        0,
        1,
        0,
        vec![0xb8, 0, 1, 0xb8, 0, 1],
        "test".into(),
        "()V".into(),
        "Parent".into(),
    )];
    // 同一方法先传入 int[]，再传入类型不匹配的 long[]。
    let ints = Reference(heap.create_basic_array(10, 1, 1).unwrap() as u32);
    let longs = Reference(heap.create_basic_array(11, 1, 1).unwrap() as u32);
    stack[0].op_stack.push(ints);
    invokestatic(&mut stack, heap, space).unwrap();
    assert_eq!(stack.pop().unwrap().local[0], ints);
    stack[0].op_stack.push(longs);
    assert!(matches!(
        invokestatic(&mut stack, heap, space),
        Err(Throwable::Error(JvmError::VerifyError { .. }))
    ));
    assert_eq!(stack[0].pc, 3);
    assert_eq!(stack[0].op_stack, [longs]);
}

#[test]
fn repeated_invocations_only_reuse_empty_buffers() {
    use tomato::common::value::StackFrameValue::{Double, Uninitialized, WideTail};
    use tomato::interpreter::instructions::opcode_return::_return;

    let mut vm = parent_and_child();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    let parent = &mut space.classes[0];
    parent.init.finish(InitState::Initialized);
    parent.constant_pool[6] = Cp::Utf8("(IJD)V".into());
    parent.method_info[0].access_flag |= MethodAccessFlag::Static as u16;
    parent.method_info[0].attributes = vec![AttributeInfo::Code(CodeAttribute::new(
        2,
        6,
        1,
        vec![0xb1],
        0,
        vec![],
    ))];
    let mut methods = std::collections::HashMap::new();
    parse_method_field(parent, &mut methods).unwrap();
    space.method_area.write().unwrap().extend(methods);
    let mut stack = vec![StackFrame::new(
        0,
        4,
        0,
        [0xb8, 0, 1].repeat(3),
        "test".into(),
        "()V".into(),
        "Parent".into(),
    )];
    stack[0].op_stack.push(Int(123));
    for i in [3, 7] {
        stack[0].op_stack.extend([Int(i), Long(-5), Double(2.5)]);
        invokestatic(&mut stack, heap, space).unwrap();
        assert_eq!(stack[0].op_stack, [Int(123)]);
        assert_eq!(
            stack[1].local,
            [
                Int(i),
                Long(-5),
                WideTail,
                Double(2.5),
                WideTail,
                Uninitialized
            ]
        );
        assert!(stack[1].op_stack.is_empty());
        stack[1].local[5] = Int(42);
        stack[1].op_stack.push(Int(-1));
        _return(&mut stack).unwrap();
    }
    // 形参表命中缓存也必须逐次拒绝错误的宽参数，并保留调用者栈。
    stack[0].op_stack.extend([Int(1), Long(2), Int(3)]);
    assert!(matches!(
        invokestatic(&mut stack, heap, space),
        Err(Throwable::Error(JvmError::VerifyError { .. }))
    ));
    assert_eq!(stack.len(), 1);
    assert_eq!(stack[0].op_stack, [Int(123), Int(1), Long(2), Int(3)]);
}
