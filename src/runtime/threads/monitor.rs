use super::*;

impl Threads {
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
