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
