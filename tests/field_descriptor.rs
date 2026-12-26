use std::io::Cursor;
use tomato::{
    classfile::class::{Class, ConstantPoolInfo as Cp, FieldAccessFlag, InitState},
    classloader::class_loader::{get_field, parse_method_field},
    common::{
        error::{JvmError, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Reference},
    },
    interpreter::instructions::{
        opcode_field::{getfield, putfield},
        opcode_new::_new,
        opcode_static::{getstatic, putstatic},
    },
    runtime::vm::Vm,
};

fn classes() -> (Vm, u32) {
    let mut vm = Vm::create();
    let (heap, metaspace) = (&mut vm.heap, &mut vm.metaspace);
    // Parent.value:I，Child.value:J。旧调用方仍引用 Child.value:I。
    for (name, descriptor) in [("Parent", "I"), ("Child", "J")] {
        let mut class = Class::new();
        class.id = metaspace.classes.len();
        class.class_name = name.into();
        if name == "Child" {
            class.super_class_name = "Parent".into();
            class.super_class_id = 0;
            class.instance_size = metaspace.classes[0].instance_size;
        }
        let pool = vec![
            Cp::Integer(0),
            Cp::Utf8("value".into()),
            Cp::Utf8(descriptor.into()),
        ];
        // field_info: flags=0, name_index=1, descriptor_index=2, attributes_count=0
        let mut bytes = Cursor::new(vec![0, 0, 0, 1, 0, 2, 0, 0]);
        class.field_info = get_field(&pool, 1, &mut bytes, &class.class_name).unwrap();
        parse_method_field(&mut class, &mut metaspace.method_area.write().unwrap()).unwrap();
        metaspace
            .class_map
            .write()
            .unwrap()
            .insert(name.into(), class.id);
        metaspace.classes.push(class);
    }

    let child = &mut metaspace.classes[1];
    child.constant_pool = vec![
        Cp::Integer(0),
        Cp::Fieldref(2, 4),
        Cp::Class(3),
        Cp::Utf8("Child".into()),
        Cp::NameAndType(5, 6),
        Cp::Utf8("value".into()),
        Cp::Utf8("I".into()),
        Cp::Fieldref(2, 8),
        Cp::NameAndType(5, 9),
        Cp::Utf8("F".into()),
    ];
    let id = heap.create_object(child).unwrap() as u32;
    (vm, id)
}

#[test]
fn fieldref_skips_a_same_named_field_with_the_wrong_descriptor() {
    let (mut vm, id) = classes();
    let (heap, metaspace) = (&mut vm.heap, &mut vm.metaspace);
    let parent_offset = metaspace.classes[0].field_info["value"].offset;
    let child_offset = metaspace.classes[1].field_info["value"].offset;
    heap.put_field_i32(id, parent_offset, 11);
    heap.put_field_i64(id, child_offset, 22);

    // getfield Child.value:I, putfield Child.value:I, getfield Child.value:F
    let code = vec![0xb4, 0, 1, 0xb5, 0, 1, 0xb4, 0, 7];
    let mut frames = vec![StackFrame::new(
        1,
        2,
        0,
        code,
        "test".into(),
        "()V".into(),
        "Child".into(),
    )];
    frames[0].op_stack.push(Reference(id));
    getfield(&mut frames, heap, metaspace).unwrap();
    assert_eq!(frames[0].op_stack.pop(), Some(Int(11)));
    frames[0].op_stack.extend([Reference(id), Int(33)]);
    putfield(&mut frames, heap, metaspace).unwrap();
    assert_eq!(heap.get_field_i32(id, parent_offset), 33);
    assert_eq!(heap.get_field_i64(id, child_offset), 22);

    frames[0].op_stack.push(Reference(id));
    assert!(matches!(
        getfield(&mut frames, heap, metaspace),
        Err(Throwable::Error(JvmError::NoSuchFieldError { field_descriptor: Some(d), .. })) if d == "F"
    ));
}

#[test]
fn numeric_putfield_rejects_a_wrong_type_and_accepts_a_narrow_int() {
    use tomato::common::value::StackFrameValue::{Byte, Float};
    let (mut vm, id) = classes();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    let offset = space.classes[0].field_info["value"].offset;
    heap.put_field_i32(id, offset, 42);
    for value in [Float(1.0), Reference(id), Byte(-1)] {
        let mut frame = StackFrame::new(
            1,
            2,
            0,
            vec![0xb5, 0, 1],
            "test".into(),
            "()V".into(),
            "Child".into(),
        );
        frame.op_stack.extend([Reference(id), value]);
        let result = putfield(&mut vec![frame], heap, space);
        if value == Byte(-1) {
            result.unwrap();
            assert_eq!(heap.get_field_i32(id, offset), -1);
        } else {
            assert_eq!(result.unwrap_err().type_name(), "VerifyError");
            assert_eq!(heap.get_field_i32(id, offset), 42);
        }
    }
}

#[test]
fn field_opcodes_require_the_matching_static_flag() {
    let (mut vm, id) = classes();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    let mut frames = vec![StackFrame::new(
        1,
        2,
        0,
        vec![0xb2, 0, 1, 0xb3, 0, 1, 0xb4, 0, 1, 0xb5, 0, 1],
        "test".into(),
        "()V".into(),
        "Child".into(),
    )];
    let mismatch = |result| {
        assert!(matches!(
            result,
            Err(Throwable::Error(
                JvmError::IncompatibleClassChangeError { .. }
            ))
        ))
    };
    mismatch(getstatic(&mut frames, heap, space));
    frames[0].pc = 3;
    frames[0].op_stack.push(Int(42));
    mismatch(putstatic(&mut frames, heap, space));

    let field = space.classes[0].field_info.get_mut("value").unwrap();
    field.access_flag |= FieldAccessFlag::Static as u16;
    *field.value.lock().unwrap() = Int(7);
    frames[0].pc = 6;
    frames[0].op_stack = vec![Reference(id)];
    mismatch(getfield(&mut frames, heap, space));
    frames[0].pc = 9;
    frames[0].op_stack = vec![Reference(id), Int(42)];
    mismatch(putfield(&mut frames, heap, space));
    assert_eq!(
        *space.classes[0].field_info["value"].value.lock().unwrap(),
        Int(7)
    );
}

#[test]
fn invalid_field_reference_and_missing_receiver_do_not_panic() {
    let (mut vm, id) = classes();
    for code in [
        vec![0xb4, 0],
        vec![0xb4, 0, 255],
        vec![0xb4, 0, 2],
        vec![0xb4, 0, 1],
    ] {
        let mut frame = StackFrame::new(1, 2, 0, code, "test".into(), "()V".into(), "Child".into());
        if frame.code != [0xb4, 0, 1] {
            frame.op_stack.push(Reference(id));
        }
        let err = getfield(&mut vec![frame], &mut vm.heap, &mut vm.metaspace).unwrap_err();
        assert_eq!(err.type_name(), "VerifyError");
    }
}

#[test]
fn final_field_checks_the_declaring_class_and_class_file_version() {
    let (mut vm, id) = classes();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    // Child.value:I 解析到 Parent.value:I，子类构造器也不能写入。
    let field = space.classes[0].field_info.get_mut("value").unwrap();
    field.access_flag |= FieldAccessFlag::Final as u16;
    let offset = field.offset;
    heap.put_field_i32(id, offset, 7);
    space.classes[0].constant_pool = space.classes[1].constant_pool.clone();
    space.classes[0].constant_pool[3] = Cp::Utf8("Parent".into());

    for (caller, version, method, allowed) in [
        (1, 52, "<init>", false),
        (0, 52, "update", true),
        (0, 53, "update", false),
        (0, 53, "<init>", true),
    ] {
        let class = &mut space.classes[caller];
        class.major_version = version;
        let mut frame = StackFrame::new(
            caller,
            2,
            1,
            vec![0xb5, 0, 1],
            method.into(),
            "()V".into(),
            class.class_name.clone(),
        );
        let before = heap.get_field_i32(id, offset);
        frame.op_stack.extend([Reference(id), Int(before + 1)]);
        let result = putfield(&mut vec![frame], heap, space);
        if allowed {
            result.unwrap();
        } else {
            assert!(matches!(
                result,
                Err(Throwable::Error(JvmError::IllegalAccessError { .. }))
            ));
        }
        assert_eq!(heap.get_field_i32(id, offset), before + i32::from(allowed));
    }
}

#[test]
fn cached_instance_field_still_checks_receiver_and_final_write() {
    let (mut vm, id) = classes();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    let field = space.classes[0].field_info.get_mut("value").unwrap();
    field.access_flag = FieldAccessFlag::Final as u16;
    let offset = field.offset;
    heap.put_field_i32(id, offset, 7);
    let mut frames = vec![StackFrame::new(
        1,
        2,
        0,
        vec![0xb4, 0, 1, 0xb4, 0, 1, 0xb5, 0, 1],
        "test".into(),
        "()V".into(),
        "Child".into(),
    )];
    frames[0].op_stack.push(Reference(id));
    getfield(&mut frames, heap, space).unwrap();
    assert_eq!(frames[0].op_stack.pop(), Some(Int(7)));

    // 再查类名会失败。缓存命中仍然要读当前值、检查 null 和 final。
    space.class_map.write().unwrap().clear();
    heap.put_field_i32(id, offset, 8);
    frames[0].op_stack.push(Reference(id));
    getfield(&mut frames, heap, space).unwrap();
    assert_eq!(frames[0].op_stack.pop(), Some(Int(8)));
    frames[0].op_stack.extend([Reference(id), Int(42)]);
    let error = putfield(&mut frames, heap, space).unwrap_err();
    assert_eq!(error.type_name(), "IllegalAccessError");
    assert_eq!(heap.get_field_i32(id, offset), 8);

    frames[0].pc = 0;
    frames[0]
        .op_stack
        .push(tomato::common::value::StackFrameValue::Null);
    let error = getfield(&mut frames, heap, space).unwrap_err();
    assert_eq!(error.type_name(), "NullPointerException");
}

#[test]
fn cached_static_read_does_not_authorize_a_final_write() {
    let (mut vm, _) = classes();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    let parent = &mut space.classes[0];
    parent.init.finish(InitState::Initialized);
    let field = parent.field_info.get_mut("value").unwrap();
    field.access_flag = FieldAccessFlag::Static as u16 | FieldAccessFlag::Final as u16;
    *field.value.lock().unwrap() = Int(7);

    // 两条指令共用 Child.value:I，实际字段在 Parent 中。
    let mut frames = vec![StackFrame::new(
        1,
        2,
        0,
        vec![0xb2, 0, 1, 0xb3, 0, 1],
        "test".into(),
        "()V".into(),
        "Child".into(),
    )];
    getstatic(&mut frames, heap, space).unwrap();
    assert_eq!(frames[0].op_stack.pop(), Some(Int(7)));
    space.class_map.write().unwrap().clear();
    frames[0].op_stack.push(Int(42));
    assert!(matches!(
        putstatic(&mut frames, heap, space),
        Err(Throwable::Error(JvmError::IllegalAccessError { .. }))
    ));
    assert_eq!(
        *space.classes[0].field_info["value"].value.lock().unwrap(),
        Int(7)
    );
    assert_eq!(
        *space.classes[1].init.state.lock().unwrap(),
        InitState::Loaded
    );
}

#[test]
fn cached_new_reuses_the_class_but_allocates_a_fresh_object() {
    let (mut vm, _) = classes();
    let (heap, space) = (&mut vm.heap, &mut vm.metaspace);
    space.classes[1].init.finish(InitState::Initialized);
    let mut frames = vec![StackFrame::new(
        1,
        2,
        0,
        vec![0xbb, 0, 2, 0xbb, 0, 2],
        "test".into(),
        "()V".into(),
        "Child".into(),
    )];
    _new(&mut frames, heap, space).unwrap();
    space.class_map.write().unwrap().clear();
    _new(&mut frames, heap, space).unwrap();
    let [Reference(first), Reference(second)] = frames[0].op_stack[..] else {
        panic!("expected two objects");
    };
    assert_ne!(first, second);
    assert_eq!(heap.get_object_class_id(first as usize).unwrap(), 1);
    assert_eq!(heap.get_object_class_id(second as usize).unwrap(), 1);
}
