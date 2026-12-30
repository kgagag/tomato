use super::*;
// 稀疏的 case 已在解码时验证严格递增。小分组顺序比较，避免增加额外跳转。
pub(super) fn lookup(
    f: &mut Function,
    key: Value,
    cases: &[(i32, BlockCall)],
    default: &BlockCall,
) {
    if cases.len() <= 4 {
        for (case, target) in cases {
            let next = f.create_block();
            let eq = f.icmp_imm(IntCC::Equal, key, i64::from(*case));
            f.brif(eq, target.block, &target.args, next, &[]);
            f.switch_to_block(next);
        }
        f.jump(default.block, &default.args);
        return;
    }
    let (left, right) = cases.split_at(cases.len() / 2);
    let low = f.create_block();
    let high = f.create_block();
    let less = f.icmp_imm(IntCC::SignedLessThan, key, i64::from(right[0].0));
    f.brif(less, low, &[], high, &[]);
    f.switch_to_block(low);
    lookup(f, key, left, default);
    f.switch_to_block(high);
    lookup(f, key, right, default);
}

pub(super) fn branch_condition(op: u8) -> Option<IntCC> {
    Some(match op {
        0x99 | 0x9f | 0xa5 | 0xc6 => IntCC::Equal,
        0x9a | 0xa0 | 0xa6 | 0xc7 => IntCC::NotEqual,
        0x9b | 0xa1 => IntCC::SignedLessThan,
        0x9c | 0xa2 => IntCC::SignedGreaterThanOrEqual,
        0x9d | 0xa3 => IntCC::SignedGreaterThan,
        0x9e | 0xa4 => IntCC::SignedLessThanOrEqual,
        _ => return None,
    })
}

pub(super) fn condition(f: &mut Function, r: &mut Registers, op: u8) -> Option<Value> {
    let k = if matches!(op, 0xa5 | 0xa6 | 0xc6 | 0xc7) {
        Ref
    } else {
        Int
    };
    let b = if (0x9f..=0xa6).contains(&op) {
        r.pop(k)?
    } else {
        f.iconst(I32, 0)
    };
    let a = r.pop(k)?;
    Some(f.icmp(branch_condition(op)?, a, b))
}

// 相邻的 cmp 和 if 可以直接使用比较条件，不必先合成 -1、0、1。
// 用交换操作数表示小于，交换时也要反转 NaN 对应的大小关系。
pub(super) fn compare_branch(
    f: &mut Function,
    r: &mut Registers,
    cmp: u8,
    branch: u8,
) -> Option<Value> {
    let kind = match cmp {
        0x94 => Long,
        0x95 | 0x96 => Float,
        _ => Double,
    };
    let b = r.pop(kind)?;
    let a = r.pop(kind)?;
    if kind == Long {
        return Some(f.icmp(branch_condition(branch)?, a, b));
    }
    let swap = matches!(branch, 0x9b | 0x9e);
    let nan_is_greater = matches!(cmp, 0x96 | 0x98) ^ swap;
    let (a, b) = if swap { (b, a) } else { (a, b) };
    let cc = match branch {
        0x99 => FloatCC::Equal,
        0x9a => FloatCC::NotEqual,
        0x9b | 0x9d if nan_is_greater => FloatCC::UnorderedOrGreaterThan,
        0x9b | 0x9d => FloatCC::GreaterThan,
        0x9c | 0x9e if nan_is_greater => FloatCC::UnorderedOrGreaterThanOrEqual,
        0x9c | 0x9e => FloatCC::GreaterThanOrEqual,
        _ => return None,
    };
    Some(f.fcmp(cc, a, b))
}
