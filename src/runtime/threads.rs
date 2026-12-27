//! 空闲时用一个原子槽记录首个监视器。重入或并存多把锁时，
//! 在管理线程状态的互斥锁下转入监视器表。等待唤醒后重新检查所有权。
use std::{
    collections::{btree_map::Entry, BTreeMap, HashMap, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering::SeqCst},
        Arc, Condvar, Mutex, OnceLock, Weak,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use super::vm::{JavaThread, Runtime, SharedRuntime};
use crate::classfile::static_value::StaticValue;
use crate::common::{
    error::{Exception, JvmError, Throwable},
    stack_frame::StackFrame,
    value::StackFrameValue,
};

#[derive(Default, Debug)]
pub struct Threads {
    runtime: OnceLock<Weak<Runtime>>,
    pub(crate) marker: OnceLock<Arc<crate::memory::gc::Marker>>,
    main: OnceLock<u32>,
    // 0 为空，INFLATED 表示必须走锁表，其他值为线程编号和对象编号。
    // 只在没有其它活动监视器且没有待交接引用时允许直接 CAS。
    thin: AtomicU64,
    table: Mutex<Table>,
    changed: Condvar,
}

#[derive(Default, Debug)]
struct Table {
    live: HashMap<u32, Thread>,
    monitors: BTreeMap<u32, Monitor>,
    references: Option<PendingReferences>,
}

// 每次 GC 只交接一个链头。ReferenceHandler 正持锁取链时，等它释放锁再交接。
#[derive(Debug)]
struct PendingReferences {
    lock: u32,
    pending: Arc<StaticValue>,
    heads: VecDeque<u32>,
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
    Blocked { object: u32 },
    // 已离开 wait 集合，重入前记住是通知还是中断先到。
    Reenter { object: u32, interrupted: bool },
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
    fn publish_references(&mut self, object: u32) -> bool {
        let Some(refs) = &mut self.references else {
            return false;
        };
        if object != refs.lock || self.monitors.contains_key(&object) {
            return false;
        }
        let mut pending = refs.pending.lock().unwrap();
        if !matches!(*pending, StackFrameValue::Null) {
            return false;
        }
        *pending = StackFrameValue::Reference(refs.heads.pop_front().unwrap());
        drop(pending);
        if refs.heads.is_empty() {
            self.references = None;
        }
        self.notify(object, true);
        true
    }

    fn try_enter(&mut self, id: u32, object: u32) -> bool {
        match self.monitors.entry(object) {
            Entry::Occupied(mut entry) => {
                let lock = entry.get_mut();
                if lock.owner != id {
                    return false;
                }
                lock.depth += 1;
            }
            Entry::Vacant(entry) => {
                entry.insert(Monitor {
                    owner: id,
                    depth: 1,
                    contended: false,
                });
            }
        }
        true
    }

    fn set_state(&mut self, id: u32, state: State) {
        if let Some(thread) = self.live.get_mut(&id) {
            thread.state = state;
        }
    }

    // notify 只选择尚在该对象等待集中的线程。竞争锁的线程不在等待集内。
    fn notify(&mut self, object: u32, all: bool) {
        for thread in self.live.values_mut() {
            if matches!(thread.state, State::Waiting { object: key, .. } if key == object) {
                thread.state = State::Reenter {
                    object,
                    interrupted: false,
                };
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
            Err(Self::not_owner())
        }
    }

    #[cold]
    fn not_owner() -> Throwable {
        Exception::IllegalMonitorStateException("Current thread is not owner".into()).into()
    }
}

// 非零且对象编号为零，不可能与真实监视器键重叠。
const INFLATED: u64 = 1 << 32;

fn monitor_key(id: u32, object: u32) -> u64 {
    (u64::from(id) << 32) | u64::from(object)
}

impl Threads {
    pub(crate) fn monitor_slot(&self) -> &AtomicU64 {
        &self.thin
    }

    // 持有 table 锁时封住快路径。与解锁 CAS 竞争时，只有成功取走锁的
    // 一方处理它。此后所有竞争者和原持有者都在 table 锁下观察同一条目。
    fn inflate(&self, table: &mut Table) {
        let key = self.thin.swap(INFLATED, SeqCst);
        if key != 0 && key != INFLATED {
            debug_assert!(table.monitors.is_empty());
            table.try_enter((key >> 32) as u32, key as u32);
        }
    }

    fn reopen(&self, table: &Table) {
        if table.monitors.is_empty() && table.references.is_none() {
            self.thin.store(0, SeqCst);
        }
    }

    pub(crate) fn pending_references(&self, lock: u32, pending: Arc<StaticValue>, head: u32) {
        let mut table = self.table.lock().unwrap();
        self.inflate(&mut table);
        let refs = table.references.get_or_insert_with(|| PendingReferences {
            lock,
            pending,
            heads: VecDeque::new(),
        });
        refs.heads.push_back(head);
        if table.publish_references(lock) {
            self.changed.notify_all();
        }
        self.reopen(&table);
    }

    pub(crate) fn gc_roots(&self, roots: &mut Vec<u32>) {
        let table = self.table.lock().unwrap();
        if let Some(refs) = &table.references {
            roots.extend(&refs.heads);
        }
        roots.extend(table.live.keys().copied());
        let key = self.thin.load(SeqCst);
        if key != 0 && key != INFLATED {
            roots.push(key as u32);
        }
        roots.extend(table.monitors.keys().copied());
        for thread in table.live.values() {
            roots.extend(thread.pending);
            match thread.state {
                State::Waiting { object, .. }
                | State::Reenter { object, .. }
                | State::Blocked { object } => roots.push(object),
                _ => {}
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
            if let Some(marker) = self.marker.get() {
                for id in thread.pending.into_iter().chain(object) {
                    marker.protect(id);
                }
            }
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

    pub(crate) fn live_ids(&self) -> Vec<u32> {
        self.table.lock().unwrap().live.keys().copied().collect()
    }

    fn register(&self, id: u32, daemon: bool) {
        if let Some(marker) = self.marker.get() {
            marker.protect(id);
        }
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
        self.inflate(&mut table);
        table.monitors.retain(|_, lock| lock.owner != id);
        if let Some(key) = table.references.as_ref().map(|refs| refs.lock) {
            table.publish_references(key);
        }
        self.changed.notify_all();
        while let Some(lock) = table.monitors.get_mut(&id) {
            lock.contended = true;
            table = self.changed.wait(table).unwrap();
            self.inflate(&mut table);
        }
        self.reopen(&table);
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
            Some(State::Blocked { .. } | State::Reenter { .. }) => 0x0401,
            Some(State::Parked { timed: false }) => 0x0291,
            Some(State::Parked { timed: true }) => 0x02a1,
            Some(State::Waiting { timed: false, .. }) => 0x0011,
            Some(State::Waiting { timed: true, .. } | State::Sleeping) => 0x0021,
        }
    }

    pub(crate) fn interrupt(&self, id: u32) {
        if let Some(thread) = self.table.lock().unwrap().live.get_mut(&id) {
            thread.interrupted = true;
            if let State::Waiting { object, .. } = thread.state {
                thread.state = State::Reenter {
                    object,
                    interrupted: true,
                };
            }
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
        let table = self.table.lock().unwrap();
        self.thin.load(SeqCst) == monitor_key(id, object) || table.check_owner(id, object).is_ok()
    }

    // 无竞争和同线程重入时直接返回。确实需要等待才交出 GC 根。
    pub(crate) fn try_enter(&self, id: u32, object: u32) -> bool {
        if let Some(marker) = self.marker.get() {
            marker.protect(object);
        }
        if self
            .thin
            .compare_exchange(0, monitor_key(id, object), SeqCst, SeqCst)
            .is_ok()
        {
            return true;
        }
        let mut table = self.table.lock().unwrap();
        self.inflate(&mut table);
        table.try_enter(id, object)
    }

    pub(crate) fn wait_enter(&self, id: u32, object: u32) {
        let mut table = self.table.lock().unwrap();
        loop {
            self.inflate(&mut table);
            if table.try_enter(id, object) {
                break;
            }
            table.monitors.get_mut(&object).unwrap().contended = true;
            table.set_state(id, State::Blocked { object });
            table = self.changed.wait(table).unwrap();
        }
        table.set_state(id, State::Runnable);
    }

    pub(crate) fn exit(&self, id: u32, object: u32) -> Result<(), Throwable> {
        if self
            .thin
            .compare_exchange(monitor_key(id, object), 0, SeqCst, SeqCst)
            .is_ok()
        {
            return Ok(());
        }
        let mut table = self.table.lock().unwrap();
        // 校验、减计数与最后一次释放共用同一条目。
        let Entry::Occupied(mut entry) = table.monitors.entry(object) else {
            return Err(Table::not_owner());
        };
        let lock = entry.get_mut();
        if lock.owner != id {
            return Err(Table::not_owner());
        }
        lock.depth -= 1;
        if lock.depth == 0 {
            let contended = entry.remove().contended;
            if table.publish_references(object) || contended {
                self.changed.notify_all();
            }
            self.reopen(&table);
        }
        Ok(())
    }

    pub(crate) fn notify(&self, id: u32, object: u32, all: bool) -> Result<(), Throwable> {
        let mut table = self.table.lock().unwrap();
        if self.thin.load(SeqCst) != monitor_key(id, object) {
            table.check_owner(id, object)?;
        }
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

    pub(crate) fn park(&self, id: u32, absolute: bool, time: i64) -> Result<(), Throwable> {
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
        let mut table = self.table.lock().unwrap();
        if let Some(key) = object {
            if self.thin.load(SeqCst) == monitor_key(id, key) {
                self.inflate(&mut table);
            }
            table.check_owner(id, key)?;
        }
        if millis < 0 {
            return Err(Exception::IllegalArgumentException("Negative timeout".into()).into());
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
            // 处理线程刚检查完 pending 就遇到 GC 时，先加入等待集再通知，避免丢唤醒。
            if table.publish_references(key) || lock.contended {
                self.changed.notify_all();
                lock.contended = false;
            }
            self.reopen(&table);
            Some(lock)
        } else {
            thread.state = State::Sleeping;
            None
        };
        let interrupted = loop {
            let thread = &table.live[&id];
            if let State::Reenter { interrupted, .. } = thread.state {
                break interrupted;
            }
            if thread.interrupted {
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
            table.set_state(id, State::Blocked { object: key });
            loop {
                self.inflate(&mut table);
                let Some(owner) = table.monitors.get_mut(&key) else {
                    break;
                };
                owner.contended = true;
                table = self.changed.wait(table).unwrap();
            }
            table.monitors.insert(key, lock);
        }
        table.set_state(id, State::Runnable);
        if interrupted {
            // JLS 17.2.1 要求先恢复全部重入层数，再清除标志并抛异常。
            table.live.get_mut(&id).unwrap().interrupted = false;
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
    use StackFrameValue::{Null, Reference};

    #[test]
    fn thin_monitor_survives_gc_inflation_and_owner_exit() {
        let threads = Threads::default();
        assert!(threads.try_enter(7, 11));
        assert_eq!(threads.thin.load(SeqCst), monitor_key(7, 11));
        let mut roots = Vec::new();
        threads.gc_roots(&mut roots);
        assert_eq!(roots, [11]);
        assert!(threads.exit(8, 11).is_err());
        assert!(threads.holds(7, 11));
        assert!(threads.try_enter(7, 12));
        assert_eq!(threads.thin.load(SeqCst), INFLATED);
        assert!(!threads.try_enter(8, 11));
        threads.exit(7, 12).unwrap();
        assert!(threads.holds(7, 11));
        threads.exit(7, 11).unwrap();
        assert_eq!(threads.thin.load(SeqCst), 0);
        assert!(threads.try_enter(7, 11));
        threads.finish(7);
        assert!(threads.try_enter(8, 11));
        threads.exit(8, 11).unwrap();
    }

    #[test]
    fn racing_monitor_transitions_preserve_exclusion_and_depth() {
        let threads = Threads::default();
        let start = std::sync::Barrier::new(4);
        let inside = AtomicU64::new(0);
        std::thread::scope(|scope| {
            for id in 1..=4 {
                let (threads, start, inside) = (&threads, &start, &inside);
                scope.spawn(move || {
                    start.wait();
                    for i in 0..2000 {
                        if !threads.try_enter(id, 17) {
                            threads.wait_enter(id, 17);
                        }
                        assert_eq!(inside.swap(id.into(), SeqCst), 0);
                        if i % 8 == 0 {
                            assert!(threads.try_enter(id, 17));
                            threads.exit(id, 17).unwrap();
                            assert!(threads.holds(id, 17));
                        }
                        assert_eq!(inside.swap(0, SeqCst), u64::from(id));
                        threads.exit(id, 17).unwrap();
                    }
                });
            }
        });
        assert_eq!(threads.thin.load(SeqCst), 0);
        assert!(threads.table.lock().unwrap().monitors.is_empty());
    }

    #[test]
    fn pre_interrupted_wait_checks_ownership_and_keeps_the_monitor() {
        let threads = Threads::default();
        threads.register(1, false);
        threads.interrupt(1);
        assert!(matches!(
            threads.wait_or_sleep(1, Some(7), 0),
            Err(Throwable::Exception(
                Exception::IllegalMonitorStateException(_)
            ))
        ));
        assert!(threads.interrupted(1, false));
        assert!(threads.try_enter(1, 7));
        assert!(matches!(
            threads.wait_or_sleep(1, Some(7), 0),
            Err(Throwable::Exception(Exception::InterruptedException(_)))
        ));
        assert!(!threads.interrupted(1, false));
        assert!(threads.holds(1, 7));
    }

    #[test]
    fn interrupted_waiter_leaves_notify_for_its_peer_and_keeps_a_gc_root() {
        let threads = Threads::default();
        for id in [1, 2] {
            threads.register(id, false);
            threads.table.lock().unwrap().set_state(
                id,
                State::Waiting {
                    object: 7,
                    timed: false,
                },
            );
        }
        assert!(threads.try_enter(3, 7));
        threads.interrupt(1);
        assert_eq!(threads.state(1), 0x0401);
        threads.notify(3, 7, false).unwrap();
        threads.interrupt(2);
        threads.exit(3, 7).unwrap();
        let mut roots = Vec::new();
        threads.gc_roots(&mut roots);
        assert!(roots.contains(&7));
        let table = threads.table.lock().unwrap();
        for id in [1, 2] {
            assert!(table.live[&id].interrupted);
            assert_eq!(
                table.live[&id].state,
                State::Reenter {
                    object: 7,
                    interrupted: id == 1
                }
            );
        }
    }

    #[test]
    fn reference_batches_wait_for_the_handler_and_survive_another_gc() {
        let threads = Threads::default();
        let pending = Arc::new(StaticValue::new(Reference(10)));
        assert!(threads.try_enter(1, 2));
        threads.pending_references(2, pending.clone(), 20);
        threads.pending_references(2, pending.clone(), 30);
        let mut roots = Vec::new();
        threads.gc_roots(&mut roots);
        assert!(roots.contains(&20) && roots.contains(&30));
        threads.exit(1, 2).unwrap();
        assert_eq!(*pending.lock().unwrap(), Reference(10));

        for expected in [Reference(20), Reference(30), Null] {
            assert!(threads.try_enter(1, 2));
            *pending.lock().unwrap() = Null;
            threads.exit(1, 2).unwrap();
            assert_eq!(*pending.lock().unwrap(), expected);
        }
    }

    #[test]
    fn gc_between_pending_check_and_wait_wakes_the_handler() {
        let threads = Threads::default();
        threads.register(1, true);
        let pending = Arc::new(StaticValue::new(Null));
        assert!(threads.try_enter(1, 2));
        threads.pending_references(2, pending.clone(), 10);
        assert_eq!(*pending.lock().unwrap(), Null);
        let start = Instant::now();
        threads.wait_or_sleep(1, Some(2), 5000).unwrap();
        assert!(start.elapsed() < Duration::from_secs(4));
        assert_eq!(*pending.lock().unwrap(), Reference(10));
        threads.exit(1, 2).unwrap();
    }

    #[test]
    fn thread_exit_waits_for_last_unlock_of_thread_object() {
        let threads = Arc::new(Threads::default());
        threads.register(2, false);
        assert!(threads.try_enter(1, 2));
        assert!(threads.try_enter(1, 2));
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
