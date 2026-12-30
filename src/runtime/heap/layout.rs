use super::*;
// 普通对象的高 28 位为类号，低 4 位为 0。数组另有一个 32 位长度。
// 一维数组直接编码基本类型或元素类。多维数组按 (类号、维数、元素类型) 共享布局。
pub(crate) const OBJECT_HEADER_SIZE: u32 = 4;
pub(crate) const ARRAY_HEADER_SIZE: u32 = 8;
pub(crate) const CLASS_SHIFT: u32 = 4;
pub(crate) const SHAPE_MASK: u32 = 15;
pub(crate) const UNRESOLVED_COMPONENT: u32 = u32::MAX;
pub(super) const UNRESOLVED_TYPE: u32 = 13;
pub(super) const MULTI: u32 = 14;

#[inline]
pub(super) fn class_bits(id: u32) -> u32 {
    assert!(id <= u32::MAX >> CLASS_SHIFT);
    id << CLASS_SHIFT
}

#[inline]
pub(super) fn is_reference_array(tag: u32) -> bool {
    tag & SHAPE_MASK >= 12
}

#[inline]
pub(super) fn array_width(tag: u32) -> u32 {
    if is_reference_array(tag) {
        4
    } else {
        primitive_width(tag as u8)
    }
}

pub(crate) fn reference_array_tag(class_id: u32) -> u32 {
    if class_id == UNRESOLVED_COMPONENT {
        UNRESOLVED_TYPE
    } else {
        class_bits(class_id) | 12
    }
}

pub(super) fn array_bytes(len: u32, width: u32) -> u64 {
    (u64::from(ARRAY_HEADER_SIZE) + u64::from(len) * u64::from(width)).next_multiple_of(8)
}

pub(crate) fn instance_bytes(class: &Class) -> u32 {
    (OBJECT_HEADER_SIZE + class.instance_size).next_multiple_of(8)
}

pub(crate) fn primitive_width(atype: u8) -> u32 {
    match atype {
        4 | 8 => 1,  // boolean, byte
        5 | 9 => 2,  // char, short
        6 | 10 => 4, // float, int
        7 | 11 => 8, // double, long
        _ => unreachable!("Invalid primitive array type"),
    }
}
