// Linux 版 Java 8 的 TCP、UDP Channel 和 Selector。Java 只拿到 VM 内的编号。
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
    time::{Duration, Instant},
};

const FD_LIMIT: i32 = 65536;
const EVENT_SIZE: usize = 12; // events: int, data: long，前四字节存 fd
const UNAVAILABLE: i32 = -2; // sun.nio.ch.IOStatus.UNAVAILABLE

struct Channel {
    // Net.socket0 先返回编号，IOUtil.setfdVal 再关联 Java FileDescriptor。唤醒管道只用编号。
    owner: Option<u32>,
    socket: Arc<Socket>,
    closing: bool,
}

#[derive(Default)]
pub(crate) struct Channels {
    sockets: HashMap<i32, Channel>,
    selectors: HashMap<i32, HashMap<i32, i32>>,
    waiters: HashMap<u32, UnixStream>,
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
                closing: false,
            },
        );
        Ok(fd)
    }

    pub(super) fn owned_socket(&self, fd: i32, id: u32) -> Option<Arc<Socket>> {
        self.sockets
            .get(&fd)
            .filter(|c| c.owner == Some(id))
            .map(|c| c.socket.clone())
    }

    pub(crate) fn pin_owners(&self, pin: impl Fn(&u32)) {
        self.sockets
            .values()
            .filter_map(|c| c.owner.as_ref())
            .chain(self.waiters.keys())
            .for_each(pin);
    }

    pub(crate) fn collect(&mut self, live: impl Fn(u32) -> bool) {
        self.sockets.retain(|_, c| c.owner.is_none_or(&live));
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
        .owned_socket(fd, id)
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
    let addr = socket_address(stack, heap, space, peer)?;
    heap.put_reference_array_element(addresses, 0, addr.into());
    let fd = heap.channels.lock().unwrap().insert(socket, Some(id))?;
    heap.put_field_i32(id, fd_offset(space), fd);
    stack.last_mut().unwrap().op_stack.push(Int(1));
    Ok(())
}

pub(super) fn socket_address(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    peer: SocketAddr,
) -> Result<u32, Throwable> {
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
    Ok(addr)
}

pub(super) fn transfer(
    frame: &mut StackFrame,
    heap: &mut Heap,
    socket: Arc<Socket>,
    op: &str,
    offset: i64,
    len: usize,
) -> Result<(), Throwable> {
    if !matches!(op, "read0" | "write0") {
        return Err(closed());
    }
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

// Selector、限时读写和 finishConnect 共用同一套等待逻辑。中断后只等剩下的时间。
fn wait(fds: &mut [PollFd<'_>], millis: i64) -> io::Result<()> {
    let start = Instant::now();
    let timeout = (millis >= 0).then(|| Duration::from_millis(millis.min(i32::MAX as i64) as u64));
    loop {
        let left = timeout.map(|d| Timespec::try_from(d.saturating_sub(start.elapsed())).unwrap());
        match poll(fds, left.as_ref()) {
            Ok(_) => return Ok(()),
            Err(rustix::io::Errno::INTR) => continue,
            Err(err) => return Err(err.into()),
        }
    }
}

// 已连接的读写可以用 shutdown 唤醒。accept、连接建立和限时 poll 还需监听
// 一个唤醒端点。signal 关闭另一端，Java 的 end() 负责区分关闭和线程中断。
fn defer_poll(
    frame: &mut StackFrame,
    heap: &Heap,
    space: &Metaspace,
    id: u32,
    blocking: Option<bool>,
    task: impl FnOnce(&Socket, Option<&UnixStream>) -> io::Result<IoResult> + Send + 'static,
) -> Result<(), Throwable> {
    let fd = heap.get_field_i32(id, fd_offset(space));
    let thread = frame.thread_object;
    let mut channels = heap.channels.lock().unwrap();
    let channel = channels
        .sockets
        .get(&fd)
        .filter(|c| c.owner == Some(id) && !c.closing)
        .ok_or_else(closed)?;
    let socket = channel.socket.clone();
    let blocking = match blocking {
        Some(b) => b,
        None => !rustix::fs::fcntl_getfl(socket.as_ref())
            .map_err(|e| io_error(e.into()))?
            .contains(rustix::fs::OFlags::NONBLOCK),
    };
    if !blocking {
        BlockingIo::defer_socket(frame, move || task(&socket, None));
        return Ok(());
    }
    let (reader, writer) = UnixStream::pair().map_err(io_error)?;
    channels.waiters.insert(thread, writer);
    let shared = heap.shared.clone();
    BlockingIo::defer_socket(frame, move || {
        let result = task(&socket, Some(&reader));
        shared.channels.lock().unwrap().waiters.remove(&thread);
        result
    });
    Ok(())
}

fn poll_socket(
    socket: &Socket,
    events: PollFlags,
    millis: i64,
    wake: Option<&UnixStream>,
) -> io::Result<PollFlags> {
    let mut fd = PollFd::new(socket, events);
    if let Some(wake) = wake {
        let mut fds = [fd, PollFd::new(wake, PollFlags::IN)];
        wait(&mut fds, millis)?;
        if !fds[1].revents().is_empty() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        return Ok(fds[0].revents());
    }
    wait(std::slice::from_mut(&mut fd), millis)?;
    Ok(fd.revents())
}

// 连接失败也会产生可写事件，必须再检查 SO_ERROR。
fn finish_connect(socket: &Socket, wake: Option<&UnixStream>) -> io::Result<IoResult> {
    let millis = if wake.is_some() { -1 } else { 0 };
    if poll_socket(socket, PollFlags::OUT, millis, wake)?.is_empty() {
        return Ok(IoResult::Byte(UNAVAILABLE));
    }
    if let Some(error) = socket.take_error()? {
        return Err(error);
    }
    Ok(IoResult::Byte(1))
}

fn endpoint(ip: IpAddr, port: u16, ipv6: bool) -> SocketAddr {
    let host = match (ipv6, ip) {
        (true, IpAddr::V4(v)) => v.to_ipv6_mapped().into(),
        _ => ip,
    };
    SocketAddr::new(host, port)
}

// receive/send 带对端地址，已连接通道的 read/write 使用同一个套接字。
fn datagram(
    frame: &mut StackFrame,
    heap: &Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    use rustix::net::{connect_unspec, recvfrom, RecvFlags};
    if op == "disconnect0" {
        frame.pop_int()?;
        let socket = channel(frame, heap, space)?;
        if let Err(err) = connect_unspec(socket.as_ref()) {
            // BSD 可能在解除关联后仍然报错，以 getpeername 确认最终状态。
            if !socket
                .peer_addr()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotConnected)
            {
                return Err(io_error(err.into()));
            }
        }
        return Ok(());
    }
    let dest = if op == "send0" {
        let port = u16::try_from(frame.pop_int()?).map_err(|_| closed())?;
        Some((ip_address(heap, space, pop_ref(frame)?)?, port))
    } else {
        None
    };
    if op == "receive0" {
        frame.pop_int()?; // connected
    }
    let len = usize::try_from(frame.pop_int()?).map_err(|_| closed())?;
    let offset = frame.pop_long()?;
    let fd = pop_ref(frame)?;
    let read = matches!(op, "receive0" | "read0");
    let mut bytes = {
        let mut buffers = heap.buffers.lock().unwrap();
        let src = buffer(&mut buffers, offset)?
            .get(..len)
            .ok_or_else(closed)?;
        if read {
            vec![0; len]
        } else {
            src.to_vec()
        }
    };
    if read {
        let receiver = if op == "receive0" {
            Some(pop_ref(frame)?)
        } else {
            None
        };
        return defer_poll(frame, heap, space, fd, None, move |socket, wake| {
            if wake.is_some() {
                poll_socket(socket, PollFlags::IN, -1, wake)?;
            }
            match recvfrom(socket, &mut bytes[..], RecvFlags::DONTWAIT) {
                Ok((n, _, peer)) => {
                    bytes.truncate(n);
                    if let Some(id) = receiver {
                        let peer = peer
                            .and_then(|addr| SocketAddr::try_from(addr).ok())
                            .ok_or(io::ErrorKind::InvalidData)?;
                        Ok(IoResult::Datagram(id, peer, offset, bytes))
                    } else {
                        Ok(IoResult::DirectBuffer(offset, bytes, n as i32))
                    }
                }
                Err(rustix::io::Errno::AGAIN) if wake.is_none() => Ok(IoResult::Byte(UNAVAILABLE)),
                Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => Ok(IoResult::Byte(-3)),
                Err(err) => Err(err.into()),
            }
        });
    }
    let peer = if let Some((ip, port)) = dest {
        let ipv6 = frame.pop_int()? != 0;
        pop_ref(frame)?;
        Some(endpoint(ip, port, ipv6).into())
    } else {
        None
    };
    let socket = heap
        .channels
        .lock()
        .unwrap()
        .owned_socket(heap.get_field_i32(fd, fd_offset(space)), fd)
        .ok_or_else(closed)?;
    BlockingIo::defer_socket(frame, move || {
        let sent = match peer {
            Some(addr) => socket.send_to(&bytes, &addr),
            None => socket.send(&bytes),
        };
        match sent {
            Ok(n) => Ok(IoResult::Byte(n as i32)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(IoResult::Byte(UNAVAILABLE)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(IoResult::Byte(-3)),
            Err(e) => Err(e),
        }
    });
    Ok(())
}

// Java 侧的选项编号由 Linux 版 SocketOptionRegistry 给出，不直接传给宿主。
fn option(socket: &Socket, level: i32, key: i32, value: Option<i32>) -> Result<i32, Throwable> {
    let result = match (level, key, value) {
        (1, 2, Some(n)) => socket.set_reuse_address(n != 0),
        (1, 6, Some(n)) => socket.set_broadcast(n != 0),
        (1, 9, Some(n)) => socket.set_keepalive(n != 0),
        (1, 7, Some(n)) => socket.set_send_buffer_size(n as usize),
        (1, 8, Some(n)) => socket.set_recv_buffer_size(n as usize),
        (1, 13, Some(n)) => socket.set_linger((n >= 0).then(|| Duration::from_secs(n as u64))),
        (6, 1, Some(n)) => socket.set_tcp_nodelay(n != 0),
        (1, 2, None) => return Ok(socket.reuse_address().map_err(io_error)? as i32),
        (1, 6, None) => return Ok(socket.broadcast().map_err(io_error)? as i32),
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
            let socket = Socket::new(
                if ipv6 { Domain::IPV6 } else { Domain::IPV4 },
                if stream { Type::STREAM } else { Type::DGRAM },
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
        "signal" => {
            let thread = frame.pop_long()? as u32;
            heap.channels.lock().unwrap().waiters.remove(&thread);
            return Ok(());
        }
        "receive0" | "send0" | "read0" | "write0" | "disconnect0" => {
            return datagram(frame, heap, space, op);
        }
        "connect0" => {
            let port = u16::try_from(frame.pop_int()?).map_err(|_| closed())?;
            let ip = ip_address(heap, space, pop_ref(frame)?)?;
            let id = pop_ref(frame)?;
            let endpoint = endpoint(ip, port, frame.pop_int()? != 0).into();
            return defer_poll(frame, heap, space, id, None, move |socket, wake| {
                // 阻塞连接也先发起非阻塞 connect，等待期间允许其他线程关闭通道。
                if wake.is_some() {
                    socket.set_nonblocking(true)?;
                }
                let result = socket.connect(&endpoint);
                if wake.is_some() {
                    socket.set_nonblocking(false)?;
                }
                match result {
                    Ok(()) => Ok(IoResult::Byte(1)),
                    Err(e)
                        if e.raw_os_error() == Some(libc::EINPROGRESS)
                            || matches!(
                                e.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                            ) =>
                    {
                        if wake.is_some() {
                            finish_connect(socket, wake)
                        } else {
                            Ok(IoResult::Byte(UNAVAILABLE))
                        }
                    }
                    Err(e) => Err(e),
                }
            });
        }
        "checkConnect" => {
            frame.pop_int()?; // readyToConnect 只是提示，重新检查当前状态
            let blocking = frame.pop_int()? != 0;
            let id = pop_ref(frame)?;
            return defer_poll(frame, heap, space, id, Some(blocking), finish_connect);
        }
        "poll" => {
            let millis = frame.pop_long()?;
            let events = PollFlags::from_bits_truncate(frame.pop_int()? as _);
            let id = pop_ref(frame)?;
            return defer_poll(
                frame,
                heap,
                space,
                id,
                Some(millis != 0),
                move |socket, wake| {
                    let ready = poll_socket(socket, events, millis, wake)?;
                    Ok(IoResult::Byte(ready.bits() as i32))
                },
            );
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
            socket
                .bind(&endpoint(ip, port, ipv6).into())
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
            let listener = pop_ref(frame)?;
            pop_ref(frame)?;
            return defer_poll(frame, heap, space, listener, None, move |socket, wake| {
                if wake.is_some() {
                    poll_socket(socket, PollFlags::IN, -1, wake)?;
                    socket.set_nonblocking(true)?;
                }
                let result = socket.accept();
                if wake.is_some() {
                    socket.set_nonblocking(false)?;
                }
                match result {
                    Ok((peer, _)) => {
                        peer.set_nonblocking(false)?;
                        Ok(IoResult::Accepted(id, addresses, peer))
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        Ok(IoResult::Byte(if wake.is_some() {
                            -3
                        } else {
                            UNAVAILABLE
                        }))
                    }
                    Err(e) => Err(e),
                }
            });
        }
        "shutdown" | "preClose0" => {
            let how = if op == "shutdown" {
                frame.pop_int()?
            } else {
                2
            };
            let id = pop_ref(frame)?;
            let fd = heap.get_field_i32(id, fd_offset(space));
            let mut channels = heap.channels.lock().unwrap();
            let channel = channels
                .sockets
                .get_mut(&fd)
                .filter(|c| c.owner == Some(id))
                .ok_or_else(closed)?;
            if op == "preClose0" {
                channel.closing = true;
            }
            let socket = channel.socket.clone();
            drop(channels);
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
