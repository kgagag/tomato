// Linux 版 Java 8 的 TCP Channel 和 Selector。Java 只拿到 VM 内的编号。
use super::{
    native_io::{io_error, pop_ref, BlockingIo, IoResult},
    native_socket::{address, ip_address},
    native_unsafe::buffer,
};
use crate::{
    classloader::class_loader::init_class,
    common::{
        error::{Exception, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Long, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use socket2::{Domain, Socket, Type};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr},
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::Arc,
    time::Duration,
};

const FD_LIMIT: i32 = 65536;
const EVENT_SIZE: usize = 12; // events: int, data: long，前四字节存 fd
const UNAVAILABLE: i32 = -2; // sun.nio.ch.IOStatus.UNAVAILABLE

struct Channel {
    // Net.socket0 先返回编号，IOUtil.setfdVal 再关联 Java FileDescriptor。唤醒管道只用编号。
    owner: Option<u32>,
    socket: Arc<Socket>,
}

#[derive(Default)]
pub(crate) struct Channels {
    sockets: HashMap<i32, Channel>,
    selectors: HashMap<i32, HashMap<i32, i32>>,
}

fn closed() -> Throwable {
    io_error(io::Error::other("Invalid channel descriptor"))
}

impl Channels {
    fn next_fd(&self) -> Result<i32, Throwable> {
        (3..FD_LIMIT)
            .find(|n| !self.sockets.contains_key(n) && !self.selectors.contains_key(n))
            .ok_or_else(|| io_error(io::Error::other("Too many open channels")))
    }

    fn insert(&mut self, socket: Socket, owner: Option<u32>) -> Result<i32, Throwable> {
        let fd = self.next_fd()?;
        self.sockets.insert(
            fd,
            Channel {
                owner,
                socket: Arc::new(socket),
            },
        );
        Ok(fd)
    }

    pub(super) fn owns(&self, fd: i32, id: u32) -> bool {
        self.sockets
            .get(&fd)
            .is_some_and(|channel| channel.owner == Some(id))
    }

    pub(crate) fn collect(&mut self, marked: &[bool]) {
        self.sockets
            .retain(|_, c| c.owner.is_none_or(|id| marked[id as usize]));
        for keys in self.selectors.values_mut() {
            keys.retain(|fd, _| self.sockets.contains_key(fd));
        }
    }

    fn socket(&self, fd: i32) -> Result<&Socket, Throwable> {
        self.sockets
            .get(&fd)
            .map(|c| c.socket.as_ref())
            .ok_or_else(closed)
    }

    pub(super) fn close(&mut self, fd: i32) {
        self.selectors.remove(&fd);
        self.sockets.remove(&fd);
        for keys in self.selectors.values_mut() {
            keys.remove(&fd);
        }
    }
}

fn fd_offset(space: &Metaspace) -> u32 {
    space.classes[space.class_id("java/io/FileDescriptor")].field_info["fd"].offset
}

fn channel(
    frame: &mut StackFrame,
    heap: &Heap,
    space: &Metaspace,
) -> Result<Arc<Socket>, Throwable> {
    let id = pop_ref(frame)?;
    let fd = heap.get_field_i32(id, fd_offset(space));
    heap.channels
        .lock()
        .unwrap()
        .sockets
        .get(&fd)
        .filter(|c| c.owner == Some(id))
        .map(|c| c.socket.clone())
        .ok_or_else(closed)
}

// 等待连接时线程已暂停。恢复执行后再给 JDK 填充 FileDescriptor 和对端地址。
pub(super) fn accepted(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    id: u32,
    addresses: u32,
    socket: Socket,
) -> Result<(), Throwable> {
    let peer = socket
        .peer_addr()
        .map_err(io_error)?
        .as_socket()
        .ok_or_else(closed)?;
    let ip = address(stack, heap, space, None, peer.ip())?;
    let class = init_class(
        &"java/net/InetSocketAddress$InetSocketAddressHolder".into(),
        stack,
        heap,
        space,
    )?
    .id;
    let holder = heap.alloc(stack, space).object(class)? as u32;
    let fields = &space.classes[class].field_info;
    heap.put_field_reference(holder, fields["addr"].offset, ip);
    heap.put_field_i32(holder, fields["port"].offset, peer.port().into());
    let class = init_class(&"java/net/InetSocketAddress".into(), stack, heap, space)?.id;
    let addr = heap.alloc(stack, space).object(class)? as u32;
    heap.put_field_reference(
        addr,
        space.classes[class].field_info["holder"].offset,
        holder,
    );
    heap.put_reference_array_element(addresses, 0, addr.into());
    let fd = heap.channels.lock().unwrap().insert(socket, Some(id))?;
    heap.put_field_i32(id, fd_offset(space), fd);
    stack.last_mut().unwrap().op_stack.push(Int(1));
    Ok(())
}

pub(super) fn transfer(
    frame: &mut StackFrame,
    heap: &mut Heap,
    fd: i32,
    op: &str,
    offset: i64,
    len: usize,
) -> Result<(), Throwable> {
    if !matches!(op, "read0" | "write0") {
        return Err(closed());
    }
    let socket = heap.channels.lock().unwrap().sockets[&fd].socket.clone();
    let read = op == "read0";
    let mut buffers = heap.buffers.lock().unwrap();
    let data = buffer(&mut buffers, offset)?
        .get(..len)
        .ok_or_else(closed)?;
    let mut bytes = if read { vec![0; len] } else { data.to_vec() };
    BlockingIo::defer_socket(frame, move || {
        let mut stream = socket.as_ref();
        let result = if read {
            stream.read(&mut bytes)
        } else {
            stream.write(&bytes)
        };
        match result {
            Ok(0) if read && len > 0 => Ok(IoResult::Byte(-1)),
            Ok(n) if read => {
                bytes.truncate(n);
                Ok(IoResult::DirectBuffer(offset, bytes, n as i32))
            }
            Ok(n) => Ok(IoResult::Byte(n as i32)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(IoResult::Byte(UNAVAILABLE)),
            Err(e) => Err(e),
        }
    });
    Ok(())
}

// Java 侧的选项编号由 Linux 版 SocketOptionRegistry 给出，不直接传给宿主。
fn option(socket: &Socket, level: i32, key: i32, value: Option<i32>) -> Result<i32, Throwable> {
    let result = match (level, key, value) {
        (1, 2, Some(n)) => socket.set_reuse_address(n != 0),
        (1, 9, Some(n)) => socket.set_keepalive(n != 0),
        (1, 7, Some(n)) => socket.set_send_buffer_size(n as usize),
        (1, 8, Some(n)) => socket.set_recv_buffer_size(n as usize),
        (1, 13, Some(n)) => socket.set_linger((n >= 0).then(|| Duration::from_secs(n as u64))),
        (6, 1, Some(n)) => socket.set_tcp_nodelay(n != 0),
        (1, 2, None) => return Ok(socket.reuse_address().map_err(io_error)? as i32),
        (1, 9, None) => return Ok(socket.keepalive().map_err(io_error)? as i32),
        (1, 7, None) => return Ok(socket.send_buffer_size().map_err(io_error)? as i32),
        (1, 8, None) => return Ok(socket.recv_buffer_size().map_err(io_error)? as i32),
        (1, 13, None) => {
            return Ok(socket
                .linger()
                .map_err(io_error)?
                .map_or(-1, |v| v.as_secs() as i32))
        }
        (6, 1, None) => return Ok(socket.tcp_nodelay().map_err(io_error)? as i32),
        _ => {
            return Err(Exception::UnsupportedOperationException(format!(
                "NIO socket option {level}/{key}"
            ))
            .into())
        }
    };
    result.map_err(io_error)?;
    Ok(0)
}

pub(super) fn invoke(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let result = match op {
        "isIPv6Available0" => Int(Socket::new(Domain::IPV6, Type::STREAM, None).is_ok() as i32),
        "pollinValue" => Int(1),
        "polloutValue" | "pollconnValue" => Int(4),
        "pollerrValue" => Int(8),
        "pollhupValue" => Int(16),
        "pollnvalValue" => Int(32),
        "isExclusiveBindAvailable" => Int(-1),
        "socket0" => {
            frame.pop_int()?; // fastLoopback
            let server = frame.pop_int()? != 0;
            let stream = frame.pop_int()? != 0;
            let ipv6 = frame.pop_int()? != 0;
            if !stream {
                return Err(Exception::UnsupportedOperationException("UDP".into()).into());
            }
            let socket = Socket::new(
                if ipv6 { Domain::IPV6 } else { Domain::IPV4 },
                Type::STREAM,
                None,
            )
            .map_err(io_error)?;
            if ipv6 {
                socket.set_only_v6(false).map_err(io_error)?;
            }
            if server {
                socket.set_reuse_address(true).map_err(io_error)?;
            }
            Int(heap.channels.lock().unwrap().insert(socket, None)?)
        }
        "setfdVal" => {
            let fd = frame.pop_int()?;
            let id = pop_ref(frame)?;
            if let Some(c) = heap.channels.lock().unwrap().sockets.get_mut(&fd) {
                if c.owner.is_some() {
                    return Err(closed());
                }
                c.owner = Some(id);
            }
            heap.put_field_i32(id, fd_offset(space), fd);
            return Ok(());
        }
        "fdVal" => Int(heap.get_field_i32(pop_ref(frame)?, fd_offset(space))),
        "configureBlocking" => {
            let blocking = frame.pop_int()? != 0;
            channel(frame, heap, space)?
                .set_nonblocking(!blocking)
                .map_err(io_error)?;
            return Ok(());
        }
        "bind0" => {
            let port = u16::try_from(frame.pop_int()?).map_err(|_| closed())?;
            let mut ip = ip_address(heap, space, pop_ref(frame)?)?.to_canonical();
            frame.pop_int()?; // exclusiveBind
            let ipv6 = frame.pop_int()? != 0;
            let socket = channel(frame, heap, space)?;
            if ip.is_unspecified() {
                ip = Ipv4Addr::LOCALHOST.into();
            }
            if !ip.is_loopback() {
                return Err(
                    Exception::UnsupportedOperationException("Loopback bind only".into()).into(),
                );
            }
            if let (true, IpAddr::V4(v)) = (ipv6, ip) {
                ip = v.to_ipv6_mapped().into();
            }
            socket
                .bind(&SocketAddr::new(ip, port).into())
                .map_err(io_error)?;
            return Ok(());
        }
        "listen" => {
            let backlog = frame.pop_int()?;
            channel(frame, heap, space)?
                .listen(backlog)
                .map_err(io_error)?;
            return Ok(());
        }
        "localPort" | "localInetAddress" => {
            let local = channel(frame, heap, space)?
                .local_addr()
                .map_err(io_error)?
                .as_socket()
                .ok_or_else(closed)?;
            if op == "localPort" {
                Int(local.port().into())
            } else {
                Reference(address(stack, heap, space, None, local.ip())?)
            }
        }
        "setIntOption0" | "getIntOption0" => {
            let value = if op == "setIntOption0" {
                frame.pop_int()?;
                Some(frame.pop_int()?)
            } else {
                None
            };
            let key = frame.pop_int()?;
            let level = frame.pop_int()?;
            frame.pop_int()?;
            let socket = channel(frame, heap, space)?;
            let n = option(&socket, level, key, value)?;
            if value.is_some() {
                return Ok(());
            }
            Int(n)
        }
        "accept0" => {
            let addresses = pop_ref(frame)?;
            let id = pop_ref(frame)?;
            let listener = channel(frame, heap, space)?;
            pop_ref(frame)?;
            BlockingIo::defer_socket(frame, move || match listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(false)?;
                    Ok(IoResult::Accepted(id, addresses, socket))
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(IoResult::Byte(UNAVAILABLE)),
                Err(e) => Err(e),
            });
            return Ok(());
        }
        "shutdown" | "preClose0" => {
            let how = if op == "shutdown" {
                frame.pop_int()?
            } else {
                2
            };
            let socket = channel(frame, heap, space)?;
            let result = socket.shutdown(match how {
                0 => Shutdown::Read,
                1 => Shutdown::Write,
                _ => Shutdown::Both,
            });
            if op == "shutdown" {
                result.map_err(io_error)?;
            }
            return Ok(());
        }
        _ => return selector(frame, heap, op),
    };
    stack.last_mut().unwrap().op_stack.push(result);
    Ok(())
}

// 用宿主 poll 实现 Java 8 EPollArrayWrapper 的就绪通知，唤醒通道也参与同一次等待。
fn selector(frame: &mut StackFrame, heap: &mut Heap, op: &str) -> Result<(), Throwable> {
    let mut channels = heap.channels.lock().unwrap();
    let result = match op {
        "fdLimit" => Int(FD_LIMIT),
        "sizeofEPollEvent" => Int(EVENT_SIZE as i32),
        "offsetofData" => Int(4),
        "makePipe" => {
            let blocking = frame.pop_int()? != 0;
            let (a, b) = UnixStream::pair().map_err(io_error)?;
            a.set_nonblocking(!blocking).map_err(io_error)?;
            b.set_nonblocking(!blocking).map_err(io_error)?;
            let reader = channels.insert(Socket::from(OwnedFd::from(a)), None)?;
            let writer = channels
                .insert(Socket::from(OwnedFd::from(b)), None)
                .inspect_err(|_| {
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
                let timeout = (millis >= 0).then(|| {
                    Timespec::try_from(Duration::from_millis(millis.min(i32::MAX as i64) as u64))
                        .unwrap()
                });
                poll(&mut fds, timeout.as_ref())?;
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
