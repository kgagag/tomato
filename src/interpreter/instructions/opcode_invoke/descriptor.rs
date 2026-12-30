use super::ParameterLayout;

// 返回一个完整类型的描述符和余下的字符串，不为每次调用分配参数列表。
fn next_type(input: &str) -> Option<(&str, &str)> {
    let base = input.trim_start_matches('[');
    let width = match base.as_bytes().first()? {
        b'L' => base.find(';').filter(|&i| i > 1)? + 1,
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' => 1,
        _ => return None,
    };
    Some(input.split_at(input.len() - base.len() + width))
}

pub(crate) fn parameter_layout(descriptor: &str) -> Option<ParameterLayout> {
    let mut rest = descriptor.strip_prefix('(')?;
    let mut parameters = Vec::new();
    let mut slots = 0;
    let mut has_reference_args = false;
    while !rest.starts_with(')') {
        let (ty, next) = next_type(rest)?;
        let start = descriptor.len() - rest.len();
        has_reference_args |= ty.starts_with(['L', '[']);
        parameters.push(start..start + ty.len());
        rest = next;
        slots += if matches!(ty, "J" | "D") { 2 } else { 1 };
    }
    let result = &rest[1..];
    if result != "V" && !next_type(result)?.1.is_empty() {
        return None;
    }
    Some(ParameterLayout {
        slots,
        parameters,
        last_call: None,
        previous_call: None,
        static_target: None,
        declared: None,
        interface_resolved: false,
        has_reference_args,
    })
}

pub fn get_parameter_count(descriptor: &str) -> usize {
    parameter_layout(descriptor).map_or(0, |layout| layout.parameters.len())
}
