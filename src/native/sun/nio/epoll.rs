use super::*;
const EVENT_SIZE: usize = 12; // events: int, data: long，前四字节存 fd

// 用宿主 poll 实现 Java 8 EPollArrayWrapper 的就绪通知，唤醒通道也参与同一次等待。
pub(super) fn selector(frame: &mut StackFrame, heap: &mut Heap, op: &str) -> Result<(), Throwable> {
    let mut channels = heap.channels.lock().unwrap();
    let result = match op {
        "fdLimit" => Int(FD_LIMIT),
        "sizeofEPollEvent" => Int(EVENT_SIZE as i32),
        "offsetofData" => Int(4),
        "makePipe" => {
            let blocking = frame.pop_int()? != 0;
            let (a, b) = poll::pair().map_err(io_error)?;
            a.set_nonblocking(!blocking).map_err(io_error)?;
            b.set_nonblocking(!blocking).map_err(io_error)?;
            let reader = channels.insert(poll::socket(a), None)?;
            let writer = channels.insert(poll::socket(b), None).inspect_err(|_| {
                channels.close(reader);
            })?;
            Long((i64::from(reader) << 32) | i64::from(writer))
        }
        "interrupt" => {
            let mut pipe = channels.socket(frame.pop_int()?)?;
            pipe.write_all(&[1]).map_err(io_error)?;
            return Ok(());
        }
        "drain" => {
            let mut pipe = channels.socket(frame.pop_int()?)?;
            let mut drained = false;
            loop {
                match pipe.read(&mut [0; 128]) {
                    Ok(0) => break,
                    Ok(_) => drained = true,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => return Err(io_error(e)),
                }
            }
            Int(drained as i32)
        }
        "closeIntFD" => {
            channels.close(frame.pop_int()?);
            return Ok(());
        }
        "epollCreate" => {
            pop_ref(frame)?;
            let fd = channels.next_fd()?;
            channels.selectors.insert(fd, HashMap::new());
            Int(fd)
        }
        "epollCtl" => {
            let events = frame.pop_int()?;
            let fd = frame.pop_int()?;
            let action = frame.pop_int()?;
            let selector = frame.pop_int()?;
            pop_ref(frame)?;
            let keys = channels.selectors.get_mut(&selector).ok_or_else(closed)?;
            match action {
                1 | 3 => {
                    keys.insert(fd, events);
                }
                2 => {
                    keys.remove(&fd);
                }
                _ => return Err(closed()),
            }
            return Ok(());
        }
        "epollWait" => {
            let selector = frame.pop_int()?;
            let millis = frame.pop_long()?;
            let max = usize::try_from(frame.pop_int()?).map_err(|_| closed())?;
            let address = frame.pop_long()?;
            pop_ref(frame)?;
            let keys = channels.selectors.get(&selector).ok_or_else(closed)?;
            let mut entries = Vec::with_capacity(keys.len());
            for (&fd, &events) in keys {
                if let Some(c) = channels.sockets.get(&fd) {
                    entries.push((
                        fd,
                        c.socket.clone(),
                        PollFlags::from_bits_truncate(events as _),
                    ));
                }
            }
            BlockingIo::defer(frame, move || {
                let mut fds: Vec<_> = entries
                    .iter()
                    .map(|(_, s, flags)| PollFd::new(s.as_ref(), *flags))
                    .collect();
                wait(&mut fds, millis)?;
                let mut data = Vec::new();
                for ((fd, _, _), ready) in entries.iter().zip(fds.iter()) {
                    if ready.revents().is_empty() {
                        continue;
                    }
                    if data.len() / EVENT_SIZE >= max {
                        break;
                    }
                    data.extend_from_slice(&(ready.revents().bits() as i32).to_ne_bytes());
                    data.extend_from_slice(&fd.to_ne_bytes());
                    data.extend_from_slice(&[0; 4]);
                }
                let count = (data.len() / EVENT_SIZE) as i32;
                Ok(IoResult::DirectBuffer(address, data, count))
            });
            return Ok(());
        }
        _ => unreachable!(),
    };
    frame.op_stack.push(result);
    Ok(())
}
