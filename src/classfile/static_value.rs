//! 静态字段保留解释器的带类型值。JIT 读取已初始化类的非 volatile 字段时，
//! 使用同一把写锁下发布的槽值，Unsafe 和反射修改也必须可见。
use crate::common::value::StackFrameValue;
use std::{
    ops::{Deref, DerefMut},
    sync::{
        atomic::{AtomicU64, Ordering},
        LockResult, Mutex, MutexGuard, PoisonError,
    },
};

#[derive(Debug)]
pub struct StaticValue {
    value: Mutex<StackFrameValue>,
    bits: AtomicU64,
}

pub struct StaticGuard<'a> {
    value: MutexGuard<'a, StackFrameValue>,
    dirty: bool,
    slot: &'a AtomicU64,
}

impl StaticValue {
    pub fn new(value: StackFrameValue) -> Self {
        Self {
            value: Mutex::new(value),
            bits: AtomicU64::new(value.slot_bits()),
        }
    }

    pub fn lock(&self) -> LockResult<StaticGuard<'_>> {
        let guard = |value| StaticGuard {
            value,
            dirty: false,
            slot: &self.bits,
        };
        match self.value.lock() {
            Ok(value) => Ok(guard(value)),
            Err(error) => Err(PoisonError::new(guard(error.into_inner()))),
        }
    }

    // 写锁释放前已经发布到同一个 64 位槽。引用仍走带类型的读取路径。
    pub(crate) fn read(&self, descriptor: &str) -> StackFrameValue {
        use StackFrameValue::*;
        match descriptor {
            "I" => Int(self.bits.load(Ordering::SeqCst) as i32),
            "J" => Long(self.bits.load(Ordering::SeqCst) as i64),
            "F" => Float(f32::from_bits(self.bits.load(Ordering::SeqCst) as u32)),
            "D" => Double(f64::from_bits(self.bits.load(Ordering::SeqCst))),
            _ => *self.lock().unwrap(),
        }
    }

    pub(crate) fn slot(&self) -> *const AtomicU64 {
        &self.bits
    }
}

impl Deref for StaticGuard<'_> {
    type Target = StackFrameValue;
    fn deref(&self) -> &Self::Target {
        &self.value
    }
}

impl DerefMut for StaticGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.dirty = true;
        &mut self.value
    }
}

impl Drop for StaticGuard<'_> {
    fn drop(&mut self) {
        if self.dirty {
            self.slot.store(self.value.slot_bits(), Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StackFrameValue::*;

    #[test]
    fn locked_writes_publish_the_current_slot_bits() {
        let field = StaticValue::new(Reference(42));
        assert_eq!(field.bits.load(Ordering::SeqCst), 42);
        for (value, bits) in [
            (Int(-1), u64::MAX),
            (Long(i64::MIN), 1 << 63),
            (Double(-0.0), 1 << 63),
            (Float(f32::from_bits(0x7fc0_1234)), 0x7fc0_1234),
            (Reference(123), 123),
            (Null, 0),
        ] {
            *field.lock().unwrap() = value;
            assert_eq!(field.bits.load(Ordering::SeqCst), bits);
        }
    }
}
