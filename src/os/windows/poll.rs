//! Java 的事件位保持不变，在 WinSock 边界转换。Java fd 始终是 VM 编号。
use socket2::Socket;
use std::{
    io,
    marker::PhantomData,
    net::{SocketAddr, TcpListener, TcpStream, UdpSocket},
    os::windows::io::AsRawSocket,
};

pub(crate) type Wake = TcpStream;
pub(crate) fn pair() -> io::Result<(Wake, Wake)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let writer = TcpStream::connect(listener.local_addr()?)?;
    loop {
        let (reader, peer) = listener.accept()?;
        if peer == writer.local_addr()? {
            return Ok((reader, writer));
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct PollFlags(i16);
impl PollFlags {
    pub const IN: Self = Self(1);
    pub const OUT: Self = Self(4);
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn bits(self) -> i16 {
        self.0
    }
    pub fn from_bits_truncate(bits: i16) -> Self {
        Self(bits & 63)
    }
}
#[repr(C)]
pub(crate) struct PollFd<'a> {
    fd: usize,
    events: i16,
    ready: i16,
    owner: PhantomData<&'a Socket>,
}
impl<'a> PollFd<'a> {
    pub fn new(socket: &'a impl AsRawSocket, flags: PollFlags) -> Self {
        let mut events = 0;
        if flags.0 & 1 != 0 {
            events |= 0x100
        }
        if flags.0 & 4 != 0 {
            events |= 0x10
        }
        Self {
            fd: socket.as_raw_socket() as usize,
            events,
            ready: 0,
            owner: PhantomData,
        }
    }
    pub fn revents(&self) -> PollFlags {
        let v = self.ready;
        PollFlags(
            (if v & 0x300 != 0 { 1 } else { 0 })
                | (if v & 0x10 != 0 { 4 } else { 0 })
                | ((v & 7) << 3),
        )
    }
}
#[link(name = "ws2_32")]
unsafe extern "system" {
    fn WSAPoll(fds: *mut PollFd<'_>, count: u32, timeout: i32) -> i32;
    fn WSAGetLastError() -> i32;
    fn ioctlsocket(fd: usize, command: i32, value: *mut u32) -> i32;
    fn connect(fd: usize, addr: *const u8, len: i32) -> i32;
}
pub(crate) fn wait(fds: &mut [PollFd<'_>], ms: i64) -> io::Result<()> {
    // SAFETY: 每个 PollFd 保留输入 socket 的借用，结构与 WSAPOLLFD 一致。
    unsafe {
        if WSAPoll(
            fds.as_mut_ptr(),
            fds.len() as u32,
            ms.clamp(-1, i32::MAX as i64) as i32,
        ) < 0
        {
            return Err(io::Error::from_raw_os_error(WSAGetLastError()));
        }
    }
    Ok(())
}
pub(crate) fn available(s: &Socket) -> io::Result<u32> {
    let mut n = 0;
    // SAFETY: FIONREAD 写入一个 ULONG。
    unsafe {
        if ioctlsocket(s.as_raw_socket() as usize, 0x4004667f, &mut n) != 0 {
            return Err(io::Error::from_raw_os_error(WSAGetLastError()));
        }
    }
    Ok(n)
}
pub(crate) fn disconnect(s: &Socket) -> io::Result<()> {
    // SAFETY: 全零的 sockaddr_storage，AF_UNSPEC 解除 UDP 关联。
    let addr = [0u64; 16];
    unsafe {
        if connect(s.as_raw_socket() as usize, addr.as_ptr().cast(), 128) != 0 {
            return Err(io::Error::from_raw_os_error(WSAGetLastError()));
        }
    }
    Ok(())
}
pub(crate) fn receive(s: &Socket, bytes: &mut [u8]) -> io::Result<(usize, Option<SocketAddr>)> {
    let udp: UdpSocket = s.try_clone()?.into();
    udp.recv_from(bytes).map(|(n, a)| (n, Some(a)))
}
pub(crate) fn pending(e: &io::Error) -> bool {
    e.raw_os_error() == Some(10036)
}

pub(crate) fn socket(s: Wake) -> Socket {
    Socket::from(s)
}
