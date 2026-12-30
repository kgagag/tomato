use super::opcode_goto::jump;
use crate::common::{error::Throwable, stack_frame::StackFrame, value::StackFrameValue};

pub fn fcmpg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[StackFrameValue::Float(f1), StackFrameValue::Float(f2)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };

    // fcmpg 遇到 NaN 时也返回 1。
    let result = if f1.is_nan() || f2.is_nan() || f1 > f2 {
        1
    } else if f1 < f2 {
        -1
    } else {
        0
    };

    frame.replace_pair(StackFrameValue::Int(result));
    Ok(())
}

pub fn lcmp(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[StackFrameValue::Long(l1), StackFrameValue::Long(l2)] = frame.operands()? else {
        return Err(frame.verify_error("Expected long"));
    };

    let result = match l1.cmp(&l2) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    };

    frame.replace_pair(StackFrameValue::Int(result));
    Ok(())
}

pub fn fcmpl(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[StackFrameValue::Float(f1), StackFrameValue::Float(f2)] = frame.operands()? else {
        return Err(frame.verify_error("Expected float"));
    };

    let result = if f1.is_nan() || f2.is_nan() {
        -1 // fcmpl 规则
    } else if f1 > f2 {
        1
    } else if f1 < f2 {
        -1
    } else {
        0
    };

    frame.replace_pair(StackFrameValue::Int(result));
    Ok(())
}

pub fn dcmpg(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[StackFrameValue::Double(d1), StackFrameValue::Double(d2)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };

    // dcmpg 遇到 NaN 时也返回 1。
    let result = if d1.is_nan() || d2.is_nan() || d1 > d2 {
        1
    } else if d1 < d2 {
        -1
    } else {
        0
    };

    frame.replace_pair(StackFrameValue::Int(result));
    Ok(())
}

pub fn dcmpl(frame: &mut StackFrame) -> Result<(), Throwable> {
    let &[StackFrameValue::Double(d1), StackFrameValue::Double(d2)] = frame.operands()? else {
        return Err(frame.verify_error("Expected double"));
    };

    let result = if d1.is_nan() || d2.is_nan() {
        -1 // dcmpl 规则：NaN 时返回 -1
    } else if d1 > d2 {
        1
    } else if d1 < d2 {
        -1
    } else {
        0
    };

    frame.replace_pair(StackFrameValue::Int(result));
    Ok(())
}

fn branch(frame: &mut StackFrame, taken: bool) -> Result<(), Throwable> {
    let Some(&[_, hi, lo, ..]) = frame.code.get(frame.pc..) else {
        return Err(frame.verify_error("Truncated branch"));
    };
    if taken {
        jump(frame, i32::from(i16::from_be_bytes([hi, lo])))
    } else {
        frame.pc += 3;
        Ok(())
    }
}

pub fn ifeq(frame: &mut StackFrame) -> Result<(), Throwable> {
    let value = frame.pop_int()?;
    branch(frame, value == 0)
}

pub fn ifne(frame: &mut StackFrame) -> Result<(), Throwable> {
    let value = frame.pop_int()?;
    branch(frame, value != 0)
}

pub fn iflt(frame: &mut StackFrame) -> Result<(), Throwable> {
    let value = frame.pop_int()?;
    branch(frame, value < 0)
}

pub fn ifge(frame: &mut StackFrame) -> Result<(), Throwable> {
    let value = frame.pop_int()?;
    branch(frame, value >= 0)
}

pub fn ifgt(frame: &mut StackFrame) -> Result<(), Throwable> {
    let value = frame.pop_int()?;
    branch(frame, value > 0)
}

pub fn ifle(frame: &mut StackFrame) -> Result<(), Throwable> {
    let value = frame.pop_int()?;
    branch(frame, value <= 0)
}

pub fn if_icmpeq(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (left, right) = frame.int_pair()?;
    frame.op_stack.truncate(frame.op_stack.len() - 2);
    branch(frame, left == right)
}

pub fn if_icmpne(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (left, right) = frame.int_pair()?;
    frame.op_stack.truncate(frame.op_stack.len() - 2);
    branch(frame, left != right)
}

pub fn if_icmplt(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (left, right) = frame.int_pair()?;
    frame.op_stack.truncate(frame.op_stack.len() - 2);
    branch(frame, left < right)
}

pub fn if_icmpge(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (left, right) = frame.int_pair()?;
    frame.op_stack.truncate(frame.op_stack.len() - 2);
    branch(frame, left >= right)
}

pub fn if_icmpgt(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (left, right) = frame.int_pair()?;
    frame.op_stack.truncate(frame.op_stack.len() - 2);
    branch(frame, left > right)
}

pub fn if_icmple(frame: &mut StackFrame) -> Result<(), Throwable> {
    let (left, right) = frame.int_pair()?;
    frame.op_stack.truncate(frame.op_stack.len() - 2);
    branch(frame, left <= right)
}

fn reference_pair(frame: &mut StackFrame) -> Result<bool, Throwable> {
    use StackFrameValue::{Null, Reference};
    let &[a @ (Reference(_) | Null), b @ (Reference(_) | Null)] = frame.operands()? else {
        return Err(frame.verify_error("Expected reference"));
    };
    frame.op_stack.truncate(frame.op_stack.len() - 2);
    Ok(a == b)
}

pub fn if_acmpeq(frame: &mut StackFrame) -> Result<(), Throwable> {
    let equal = reference_pair(frame)?;
    branch(frame, equal)
}

pub fn if_acmpne(frame: &mut StackFrame) -> Result<(), Throwable> {
    let equal = reference_pair(frame)?;
    branch(frame, !equal)
}

pub fn ifnonnull(frame: &mut StackFrame) -> Result<(), Throwable> {
    let value = frame.pop_reference()?;
    branch(frame, value != StackFrameValue::Null)
}

pub fn ifnull(frame: &mut StackFrame) -> Result<(), Throwable> {
    let value = frame.pop_reference()?;
    branch(frame, value == StackFrameValue::Null)
}

// 跳过操作码和填充字节。每个表项是相对于方法起点四字节对齐的大端整数。
fn switch_words(frame: &StackFrame) -> Result<&[[u8; 4]], Throwable> {
    let start = (frame.pc + 4) & !3;
    let bytes = frame
        .code
        .get(start..)
        .ok_or_else(|| frame.verify_error("Truncated switch"))?;
    Ok(bytes.as_chunks::<4>().0)
}

pub fn lookupswitch(frame: &mut StackFrame) -> Result<(), Throwable> {
    let key = frame.pop_int()?;
    let [default, count, words @ ..] = switch_words(frame)? else {
        return Err(frame.verify_error("Truncated lookupswitch"));
    };
    let count = i32::from_be_bytes(*count);
    if count < 0 || count as usize > words.len() / 2 {
        return Err(frame.verify_error("Invalid lookupswitch size"));
    }
    let mut offset = *default;
    let mut previous = None;
    for pair in words[..count as usize * 2].chunks_exact(2) {
        let candidate = i32::from_be_bytes(pair[0]);
        if previous.is_some_and(|k| k >= candidate) {
            return Err(frame.verify_error("Unsorted lookupswitch keys"));
        }
        previous = Some(candidate);
        if key == candidate {
            offset = pair[1];
        }
    }
    jump(frame, i32::from_be_bytes(offset))
}

pub fn tableswitch(frame: &mut StackFrame) -> Result<(), Throwable> {
    let key = frame.pop_int()?;
    let [default, low, high, words @ ..] = switch_words(frame)? else {
        return Err(frame.verify_error("Truncated tableswitch"));
    };
    let low = i32::from_be_bytes(*low);
    let high = i32::from_be_bytes(*high);
    if low > high || i64::from(high) - i64::from(low) >= words.len() as i64 {
        return Err(frame.verify_error("Invalid tableswitch range"));
    }
    let offset = if (low..=high).contains(&key) {
        words[(i64::from(key) - i64::from(low)) as usize]
    } else {
        *default
    };
    jump(frame, i32::from_be_bytes(offset))
}
