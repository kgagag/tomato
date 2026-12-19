//! Java 监视器和线程状态共用一把短时锁。等待条件时释放它，
//! 唤醒后重新检查各自的条件。这里绝不在持锁期间获取 Vm 锁。
use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, OnceLock, Weak},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use super::vm::{JavaThread, SharedRuntime, Vm};
use crate::common::{
    error::{Exception, JvmError, Throwable},
    stack_frame::StackFrame,
};

#[derive(Default, Debug)]
pub struct Threads {
    runtime: OnceLock<Weak<Mutex<Vm>>>,
    main: OnceLock<u32>,
    table: Mutex<Table>,
    changed: Condvar,
}

#[derive(Default, Debug)]
struct Table {
    live: HashMap<u32, Thread>,
    monitors: HashMap<u32, Monitor>,
}

#[derive(Debug)]
struct Thread {
    daemon: bool,
    interrupted: bool,
    permit: bool,
    // 主线程入口参数或未捕获异常在两次进入解释器之间仍然存活。
    pending: Option<u32>,
    state: State,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Runnable,
    Blocked,
    Sleeping,
    Parked { timed: bool },
    Waiting { object: u32, timed: bool },
}

#[derive(Debug)]
struct Monitor {
    owner: u32,
    depth: usize,
    // 有线程等着拿这把锁时，最后一次解锁才需要唤醒它们。
    contended: bool,
}

impl Table {
    fn set_state(&mut self, id: u32, state: State) {
        if let Some(thread) = self.live.get_mut(&id) {
            thread.state = state;
        }
    }

    // notify 只选择尚在该对象等待集中的线程。竞争锁的线程不在等待集内。
    fn notify(&mut self, object: u32, all: bool) {
        for thread in self.live.values_mut() {
            if matches!(thread.state, State::Waiting { object: key, .. } if key == object)
                && !thread.interrupted
            {
                thread.state = State::Blocked;
                if !all {
                    break;
                }
            }
        }
    }

    fn check_owner(&self, id: u32, object: u32) -> Result<(), Throwable> {
        if self.monitors.get(&object).is_some_and(|m| m.owner == id) {
            Ok(())
        } else {
            Err(
                Exception::IllegalMonitorStateException("Current thread is not owner".into())
                    .into(),
            )
        }
    }
}

impl Threads {
    pub(crate) fn gc_roots(&self, roots: &mut Vec<u32>) {
        let table = self.table.lock().unwrap();
        roots.extend(table.live.keys().copied());
        roots.extend(table.monitors.keys().copied());
        for thread in table.live.values() {
            roots.extend(thread.pending);
            if let State::Waiting { object, .. } = thread.state {
                roots.push(object);
            }
        }
    }

    pub(super) fn attach(&self, runtime: &SharedRuntime) {
        self.runtime
            .set(Arc::downgrade(runtime))
            .expect("VM already attached");
    }

    pub fn set_pending(&self, id: u32, object: Option<u32>) {
        if let Some(thread) = self.table.lock().unwrap().live.get_mut(&id) {
            thread.pending = object;
        }
    }

    pub fn register_main(&self, id: u32) {
        self.main.set(id).expect("main thread already registered");
        self.register(id, false);
    }

    pub(crate) fn main_id(&self) -> u32 {
        self.main.get().copied().unwrap_or(0)
    }

    fn register(&self, id: u32, daemon: bool) {
        self.table.lock().unwrap().live.insert(
            id,
            Thread {
                daemon,
                interrupted: false,
                permit: false,
                pending: None,
                state: State::Runnable,
            },
        );
    }

    pub(crate) fn start(
        self: &Arc<Self>,
        id: u32,
        daemon: bool,
        entry: StackFrame,
    ) -> Result<(), Throwable> {
        let runtime = self
            .runtime
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| Exception::IllegalStateException("VM not running".into()))?;
        self.register(id, daemon);
        let threads = Arc::clone(self);
        let result = std::thread::Builder::new()
            .name(format!("java-{id}"))
            .spawn(move || {
                // 即使解释器异常退出也要唤醒 join 调用者。
                let _exit = OnExit(threads, id);
                let mut worker = JavaThread::new(runtime, id);
                if let Err(error @ (Throwable::Exception(_) | Throwable::Error(_))) =
                    worker.run_entry(entry)
                {
                    eprintln!("Java thread {id}: {error:?}");
                }
            });
        if let Err(error) = result {
            self.table.lock().unwrap().live.remove(&id);
            self.changed.notify_all();
            return Err(JvmError::out_of_memory(0, 0, error.to_string()).into());
        }
        Ok(())
    }

    pub fn finish(&self, id: u32) {
        // join 在 Thread 对象锁内检查 isAlive 并调用 wait。终止通知也必须
        // 等待该锁可用，否则可能恰好发生在这两个操作之间。
        let mut table = self.table.lock().unwrap();
        table.monitors.retain(|_, lock| lock.owner != id);
        self.changed.notify_all();
        while let Some(lock) = table.monitors.get_mut(&id) {
            lock.contended = true;
            table = self.changed.wait(table).unwrap();
        }
        table.live.remove(&id);
        table.notify(id, true);
        self.changed.notify_all();
    }

    pub fn await_non_daemons(&self) {
        let mut table = self.table.lock().unwrap();
        while table.live.values().any(|t| !t.daemon) {
            table = self.changed.wait(table).unwrap();
        }
    }

    // JDK 8 sun.misc.VM.toThreadState 使用 JVMTI 状态位。
    pub(crate) fn state(&self, id: u32) -> i32 {
        match self.table.lock().unwrap().live.get(&id).map(|t| t.state) {
            None => 0,
            Some(State::Runnable) => 0x0005,
            Some(State::Blocked) => 0x0401,
            Some(State::Parked { timed: false }) => 0x0291,
            Some(State::Parked { timed: true }) => 0x02a1,
            Some(State::Waiting { timed: false, .. }) => 0x0011,
            Some(State::Waiting { timed: true, .. } | State::Sleeping) => 0x0021,
        }
    }

    pub(crate) fn interrupt(&self, id: u32) {
        if let Some(thread) = self.table.lock().unwrap().live.get_mut(&id) {
            thread.interrupted = true;
            self.changed.notify_all();
        }
    }

    pub(crate) fn interrupted(&self, id: u32, clear: bool) -> bool {
        let mut table = self.table.lock().unwrap();
        let Some(thread) = table.live.get_mut(&id) else {
            return false;
        };
        if clear {
            std::mem::take(&mut thread.interrupted)
        } else {
            thread.interrupted
        }
    }

    pub(crate) fn holds(&self, id: u32, object: u32) -> bool {
        self.table.lock().unwrap().check_owner(id, object).is_ok()
    }

    pub(crate) fn enter(&self, id: u32, object: u32, nested: bool) -> Result<(), Throwable> {
        let mut table = self.table.lock().unwrap();
        while let Some(lock) = table.monitors.get_mut(&object) {
            if lock.owner == id {
                lock.depth += 1;
                return Ok(());
            }
            if nested {
                return Err(Exception::UnsupportedOperationException(
                    "Contended monitor during nested class initialization".into(),
                )
                .into());
            }
            lock.contended = true;
            table.set_state(id, State::Blocked);
            table = self.changed.wait(table).unwrap();
        }
        table.set_state(id, State::Runnable);
        table.monitors.insert(
            object,
            Monitor {
                owner: id,
                depth: 1,
                contended: false,
            },
        );
        Ok(())
    }

    pub(crate) fn exit(&self, id: u32, object: u32) -> Result<(), Throwable> {
        let mut table = self.table.lock().unwrap();
        table.check_owner(id, object)?;
        let lock = table.monitors.get_mut(&object).unwrap();
        lock.depth -= 1;
        if lock.depth == 0 {
            let contended = lock.contended;
            table.monitors.remove(&object);
            if contended {
                self.changed.notify_all();
            }
        }
        Ok(())
    }

    pub(crate) fn notify(&self, id: u32, object: u32, all: bool) -> Result<(), Throwable> {
        let mut table = self.table.lock().unwrap();
        table.check_owner(id, object)?;
        table.notify(object, all);
        self.changed.notify_all();
        Ok(())
    }

    // 每个线程最多存一张许可。即使先 unpark 后 park，也不会丢失唤醒。
    pub(crate) fn unpark(&self, id: u32) {
        let mut table = self.table.lock().unwrap();
        if let Some(thread) = table.live.get_mut(&id) {
            thread.permit = true;
            if matches!(thread.state, State::Parked { .. }) {
                self.changed.notify_all();
            }
        }
    }

    pub(crate) fn park(
        &self,
        id: u32,
        absolute: bool,
        time: i64,
        nested: bool,
    ) -> Result<(), Throwable> {
        let start = Instant::now();
        let mut table = self.table.lock().unwrap();
        loop {
            let thread = table
                .live
                .get_mut(&id)
                .ok_or_else(|| Exception::IllegalStateException("Thread not registered".into()))?;
            // park 不释放监视器，也不清除中断标志。
            if std::mem::take(&mut thread.permit) || thread.interrupted || time < 0 {
                break;
            }
            // parkUntil 使用绝对毫秒时间，parkNanos 使用相对纳秒时间。
            let left = if absolute {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                Duration::from_millis(time as u64).saturating_sub(now)
            } else {
                Duration::from_nanos(time as u64).saturating_sub(start.elapsed())
            };
            let timed = absolute || time != 0;
            if timed && left.is_zero() {
                break;
            }
            if nested {
                return Err(Exception::UnsupportedOperationException(
                    "Blocking park during nested class initialization".into(),
                )
                .into());
            }
            thread.state = State::Parked { timed };
            table = if timed {
                self.changed.wait_timeout(table, left).unwrap().0
            } else {
                self.changed.wait(table).unwrap()
            };
        }
        table.set_state(id, State::Runnable);
        Ok(())
    }

    // sleep 保留所有监视器；wait 仅释放目标监视器，并在返回或抛中断前恢复重入深度。
    pub(crate) fn wait_or_sleep(
        &self,
        id: u32,
        object: Option<u32>,
        millis: i64,
    ) -> Result<(), Throwable> {
        if millis < 0 {
            return Err(Exception::IllegalArgumentException("Negative timeout".into()).into());
        }
        let mut table = self.table.lock().unwrap();
        if let Some(key) = object {
            table.check_owner(id, key)?;
        }
        let thread = table
            .live
            .get_mut(&id)
            .ok_or_else(|| Exception::IllegalStateException("Thread not registered".into()))?;
        if std::mem::take(&mut thread.interrupted) {
            return Err(Exception::InterruptedException("interrupted".into()).into());
        }
        let timeout = Duration::from_millis(millis as u64);
        let start = Instant::now();
        let held = if let Some(key) = object {
            thread.state = State::Waiting {
                object: key,
                timed: millis != 0,
            };
            let mut lock = table.monitors.remove(&key).unwrap();
            if lock.contended {
                self.changed.notify_all();
                lock.contended = false;
            }
            Some(lock)
        } else {
            thread.state = State::Sleeping;
            None
        };
        let interrupted = loop {
            let thread = table.live.get_mut(&id).unwrap();
            if thread.state == State::Blocked {
                break false;
            }
            if std::mem::take(&mut thread.interrupted) {
                break true;
            }
            if millis == 0 && object.is_some() {
                table = self.changed.wait(table).unwrap();
            } else {
                let Some(left) = timeout.checked_sub(start.elapsed()) else {
                    break false;
                };
                table = self.changed.wait_timeout(table, left).unwrap().0;
            }
        };
        if let (Some(key), Some(lock)) = (object, held) {
            table.set_state(id, State::Blocked);
            while let Some(owner) = table.monitors.get_mut(&key) {
                owner.contended = true;
                table = self.changed.wait(table).unwrap();
            }
            table.monitors.insert(key, lock);
        }
        table.set_state(id, State::Runnable);
        if interrupted {
            return Err(Exception::InterruptedException("interrupted".into()).into());
        }
        Ok(())
    }
}

struct OnExit(Arc<Threads>, u32);

impl Drop for OnExit {
    fn drop(&mut self) {
        self.0.finish(self.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_exit_waits_for_last_unlock_of_thread_object() {
        let threads = Arc::new(Threads::default());
        threads.register(2, false);
        threads.enter(1, 2, false).unwrap();
        threads.enter(1, 2, false).unwrap();
        let worker = threads.clone();
        let (done, finished) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            worker.finish(2);
            done.send(()).unwrap();
        });

        let start = Instant::now();
        while !threads.table.lock().unwrap().monitors[&2].contended {
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::yield_now();
        }
        threads.exit(1, 2).unwrap();
        assert_ne!(threads.state(2), 0);
        threads.exit(1, 2).unwrap();
        finished.recv_timeout(Duration::from_secs(3)).unwrap();
        handle.join().unwrap();
        assert_eq!(threads.state(2), 0);
    }
}
