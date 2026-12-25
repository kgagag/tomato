//! 每个 Java 线程单独记录常见接收者。这里只影响内联选择，不能替代实际类型检查。
use crate::classfile::class::{InvocationKind, MethodIndex};
type Target = (InvocationKind, u32, MethodIndex);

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
