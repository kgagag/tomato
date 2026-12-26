pub fn u8s_to_u16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes(bytes.try_into().unwrap())
}

pub fn u8s_to_i16(bytes: &[u8]) -> i16 {
    i16::from_be_bytes(bytes.try_into().unwrap())
}

pub fn u8s_to_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().unwrap())
}

pub fn u8s_to_u64(bytes: &[u8]) -> u64 {
    u64::from_be_bytes(bytes.try_into().unwrap())
}

pub fn char_to_bytes(c: char) -> Vec<u8> {
    //c.encode_utf8(dst)
    let mut buffer = [0; 4];
    let encoded = c.encode_utf8(&mut buffer);
    encoded.as_bytes().to_vec()
}

pub fn bytes_to_chars(bytes: Vec<u8>) -> Vec<char> {
    let string = String::from_utf8(bytes).expect("Invalid UTF-8 sequence");
    string.chars().collect()
}

pub fn split_u64_to_u8(value: u64) -> [u8; 8] {
    [
        ((value >> 56) & 0xFF) as u8, // 最高字节（第7字节）
        ((value >> 48) & 0xFF) as u8, // 第6字节
        ((value >> 40) & 0xFF) as u8, // 第5字节
        ((value >> 32) & 0xFF) as u8, // 第4字节
        ((value >> 24) & 0xFF) as u8, // 第3字节
        ((value >> 16) & 0xFF) as u8, // 第2字节
        ((value >> 8) & 0xFF) as u8,  // 第1字节
        (value & 0xFF) as u8,         // 最低字节（第0字节）
    ]
}

pub fn combine_u8_to_u32(bytes: [u8; 4]) -> u32 {
    (bytes[0] as u32) << 24 | (bytes[1] as u32) << 16 | (bytes[2] as u32) << 8 | (bytes[3] as u32)
}

pub fn split_i32_to_u8(value: i32) -> [u8; 4] {
    [
        ((value >> 24) & 0xFF) as u8, // 最高字节
        ((value >> 16) & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        (value & 0xFF) as u8, // 最低字节
    ]
}

pub fn split_u32_to_u8(value: u32) -> [u8; 4] {
    [
        ((value >> 24) & 0xFF) as u8, // 最高字节
        ((value >> 16) & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        (value & 0xFF) as u8, // 最低字节
    ]
}

pub fn split_i64_to_u8(value: i64) -> [u8; 8] {
    [
        ((value >> 56) & 0xFF) as u8, // 最高字节
        ((value >> 48) & 0xFF) as u8,
        ((value >> 40) & 0xFF) as u8,
        ((value >> 32) & 0xFF) as u8,
        ((value >> 24) & 0xFF) as u8,
        ((value >> 16) & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        (value & 0xFF) as u8, // 最低字节
    ]
}

pub fn split_i16_to_u8(value: i16) -> [u8; 2] {
    [
        ((value >> 8) & 0xFF) as u8, // 高字节
        (value & 0xFF) as u8,        // 低字节
    ]
}

pub fn split_u16_to_u8(value: u16) -> [u8; 2] {
    [
        ((value >> 8) & 0xFF) as u8, // 高字节
        (value & 0xFF) as u8,        // 低字节
    ]
}

// MUTF-8 按 UTF-16 码元编码，允许代理项，NUL 只能写成 C0 80。
// 与 OpenJDK 一致，主版本号小于 48 的旧类文件允许过长编码。
pub fn decode_java_mutf8(mut bytes: &[u8], major_version: u16) -> Option<String> {
    let mut units = Vec::with_capacity(bytes.len());
    while !bytes.is_empty() {
        let (unit, rest) = match bytes {
            [b @ 1..=0x7f, rest @ ..] => (u16::from(*b), rest),
            [0xc0, 0x80, rest @ ..] => (0, rest),
            [a @ 0xc0..=0xdf, b @ 0x80..=0xbf, rest @ ..] if *a >= 0xc2 || major_version < 48 => {
                ((u16::from(a & 0x1f) << 6) | u16::from(b & 0x3f), rest)
            }
            [a @ 0xe0..=0xef, b @ 0x80..=0xbf, c @ 0x80..=0xbf, rest @ ..]
                if *a != 0xe0 || *b >= 0xa0 || major_version < 48 =>
            {
                let unit =
                    (u16::from(a & 0x0f) << 12) | (u16::from(b & 0x3f) << 6) | u16::from(c & 0x3f);
                (unit, rest)
            }
            _ => return None,
        };
        units.push(unit);
        bytes = rest;
    }
    Some(String::from_utf16_lossy(&units))
}

#[cfg(test)]
mod tests {
    use super::decode_java_mutf8;

    #[test]
    fn modified_utf8_decodes_nul_and_surrogate_pairs() {
        let bytes = [0x41, 0xc0, 0x80, 0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80];
        assert_eq!(decode_java_mutf8(&bytes, 52).as_deref(), Some("A\0😀"));
        assert_eq!(decode_java_mutf8(&bytes[3..6], 52).as_deref(), Some("�"));
    }

    #[test]
    fn modified_utf8_checks_encoding_boundaries() {
        let bytes = b"\x01\x7f\xc2\x80\xdf\xbf\xe0\xa0\x80\xef\xbf\xbf";
        assert_eq!(
            decode_java_mutf8(bytes, 52).as_deref(),
            Some("\x01\x7f\u{80}\u{7ff}\u{800}\u{ffff}")
        );
        for bytes in [&b"\xc0\x81"[..], b"\xc1\xbf", b"\xe0\x9f\xbf"] {
            assert!(decode_java_mutf8(bytes, 48).is_none());
            assert!(decode_java_mutf8(bytes, 47).is_some());
        }
        for bytes in [&b"\0"[..], b"\xc2", b"\xe1\x80", b"\xf0\x9f\x98\x80"] {
            assert!(decode_java_mutf8(bytes, 47).is_none());
        }
    }
}
