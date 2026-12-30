//! JDK 8 WindowsSelectorImpl 把描述符分组后分别调用 poll0。
//! PollArray 的布局来自 Java 类库，与宿主的 SOCKET 宽度无关。
use super::*;

pub(super) fn invoke(frame: &mut StackFrame, heap: &Heap, op: &str) -> Result<(), Throwable> {
    if op == "poll0" {
        return select(frame, heap);
    }
    let fd = frame.pop_int()?;
    pop_ref(frame)?;
    let socket = heap
        .channels
        .lock()
        .unwrap()
        .sockets
        .get(&fd)
        .ok_or_else(closed)?
        .socket
        .clone();
    let mut stream = socket.as_ref();
    match op {
        "setWakeupSocket0" => stream.write_all(&[1]).map_err(io_error)?,
        "resetWakeupSocket0" => {
            // Java 的 interruptTriggered 只允许一个未消费的唤醒字节。
            if !poll_socket(stream, PollFlags::IN, 0, None)
                .map_err(io_error)?
                .is_empty()
            {
                stream.read_exact(&mut [0]).map_err(io_error)?;
            }
        }
        // 这里只订阅普通就绪及错误，未订阅 OOB。
        "discardUrgentData" => frame.op_stack.push(Int(0)),
        _ => unreachable!(),
    }
    Ok(())
}

fn select(frame: &mut StackFrame, heap: &Heap) -> Result<(), Throwable> {
    let timeout = frame.pop_long()?;
    let errors = pop_ref(frame)?;
    let writes = pop_ref(frame)?;
    let reads = pop_ref(frame)?;
    let count = usize::try_from(frame.pop_int()?).map_err(|_| closed())?;
    let address = frame.pop_long()?;
    pop_ref(frame)?;
    let arrays = [reads, writes, errors];
    if count > 1024
        || arrays.iter().any(|&id| {
            !heap.is_array(id as usize)
                || heap.get_array_info(id) != (None, 10, 1)
                || heap.get_array_length(id) as usize <= count
        })
    {
        return Err(closed());
    }
    let mut entries = Vec::with_capacity(count);
    {
        let mut buffers = heap.buffers.lock().unwrap();
        let data = buffer(&mut buffers, address)?
            .get(..count * 8)
            .ok_or_else(closed)?;
        let channels = heap.channels.lock().unwrap();
        for row in data.chunks_exact(8) {
            let fd = i32::from_ne_bytes(row[..4].try_into().unwrap());
            let events = i16::from_ne_bytes([row[4], row[5]]);
            let c = channels.sockets.get(&fd).ok_or_else(closed)?;
            entries.push((
                fd,
                c.socket.clone(),
                PollFlags::from_bits_truncate(events as _),
            ));
        }
    }
    // 不持有堆锁、通道表锁或 Java 缓冲区地址进入阻塞等待。
    BlockingIo::defer(frame, move || {
        let mut fds: Vec<_> = entries
            .iter()
            .map(|(_, s, flags)| PollFd::new(s.as_ref(), *flags))
            .collect();
        wait(&mut fds, timeout)?;
        let mut ready = [Vec::new(), Vec::new(), Vec::new()];
        for ((fd, _, _), p) in entries.iter().zip(fds) {
            let flags = p.revents().bits();
            if flags & 1 != 0 {
                ready[0].push(*fd);
            }
            if flags & 4 != 0 {
                ready[1].push(*fd);
            }
            if flags & (8 | 16 | 32) != 0 {
                ready[2].push(*fd);
            }
        }
        Ok(IoResult::Selected(arrays, ready))
    });
    Ok(())
}
