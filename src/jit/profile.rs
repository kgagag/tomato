//! 每个 Java 线程单独记录接收者和分支。统计只影响优化选择，不能替代运行时检查。
use crate::classfile::class::{InvocationKind, MethodIndex};
type Target = (InvocationKind, u32, MethodIndex);

// 每个线程按需分配一张小表。槽位冲突时重新采样，不能把别的方法的统计带进来。
#[derive(Default, Debug)]
pub(crate) struct Branches(Vec<Branch>);

#[derive(Default, Debug, Clone, Copy)]
struct Branch {
    site: (u32, u16, u16),
    taken: u8,
    fallthrough: u8,
}

impl Branches {
    const SLOTS: usize = 512;

    fn index(class: usize, method: u16, pc: usize) -> usize {
        (class * 31 + method as usize * 17 + pc) % Self::SLOTS
    }

    pub(crate) fn record(&mut self, class: usize, method: u16, pc: usize, taken: bool) {
        if self.0.is_empty() {
            self.0.resize(Self::SLOTS, Branch::default());
        }
        let entry = &mut self.0[Self::index(class, method, pc)];
        let site = (class as u32, method, pc as u16);
        if entry.site != site {
            *entry = Branch {
                site,
                ..Branch::default()
            };
        }
        if entry.taken == u8::MAX || entry.fallthrough == u8::MAX {
            entry.taken /= 2;
            entry.fallthrough /= 2;
        }
        if taken {
            entry.taken += 1;
        } else {
            entry.fallthrough += 1;
        }
    }

    // brif 的第 0 条边是跳转，第 1 条是顺序执行。样本少或两边接近时仍按原顺序搜索。
    pub(crate) fn cold_side(&self, class: usize, method: u16, pc: usize) -> Option<usize> {
        let entry = self.0.get(Self::index(class, method, pc))?;
        let taken = u16::from(entry.taken);
        let next = u16::from(entry.fallthrough);
        if entry.site != (class as u32, method, pc as u16) || taken + next < 16 {
            return None;
        }
        (taken.max(next) >= 7 * taken.min(next)).then_some(usize::from(taken > next))
    }
}

#[derive(Default, Debug)]
pub(crate) struct Receivers {
    top: [Option<(Target, u32)>; 2],
}

impl Receivers {
    pub(crate) fn record(&mut self, kind: InvocationKind, id: u32, method: MethodIndex) {
        let key = (kind, id, method);
        // 早期偶然出现的两个类不应永久占住记录。未命中时衰减计数。
        if let Some((_, n)) = self.top.iter_mut().flatten().find(|(t, _)| *t == key) {
            *n = n.saturating_add(1);
        } else if let Some(slot) = self.top.iter_mut().find(|s| s.is_none()) {
            *slot = Some((key, 1));
        } else {
            for slot in &mut self.top {
                let (t, n) = slot.unwrap();
                *slot = (n > 1).then_some((t, n - 1));
            }
        }
        if self.top[1].is_some_and(|(_, count)| count > self.top[0].unwrap().1) {
            self.top.swap(0, 1);
        }
    }

    pub(crate) fn target(&self, index: usize) -> Option<Target> {
        self.top[index].map(|(target, _)| target)
    }
}

#[cfg(test)]
mod tests {
    use super::Branches;

    #[test]
    fn branches_need_a_clear_bias_and_follow_changed_input() {
        let mut branches = Branches::default();
        for _ in 0..15 {
            branches.record(3, 2, 17, true);
        }
        assert_eq!(branches.cold_side(3, 2, 17), None);
        branches.record(3, 2, 17, false);
        assert_eq!(branches.cold_side(3, 2, 17), Some(1));
        for _ in 0..14 {
            branches.record(3, 2, 17, false);
        }
        assert_eq!(branches.cold_side(3, 2, 17), None);
        for _ in 0..1000 {
            branches.record(3, 2, 17, false);
        }
        assert_eq!(branches.cold_side(3, 2, 17), Some(0));
    }

    #[test]
    fn a_collision_must_not_reuse_another_sites_counts() {
        let mut branches = Branches::default();
        for _ in 0..20 {
            branches.record(3, 2, 17, true);
        }
        let other = 17 + Branches::SLOTS;
        assert_eq!(branches.cold_side(3, 2, other), None);
        branches.record(3, 2, other, true);
        assert_eq!(branches.cold_side(3, 2, 17), None);
        assert_eq!(branches.cold_side(3, 2, other), None);
    }
}
