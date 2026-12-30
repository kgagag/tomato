use rustix::event::{poll, Timespec};
pub(crate) use rustix::event::{PollFd, PollFlags};
use socket2::Socket;
pub(crate) use std::os::unix::net::UnixStream as Wake;
use std::{
    io,
    net::SocketAddr,
    time::{Duration, Instant},
};
pub(crate) fn pair() -> io::Result<(Wake, Wake)> {
    Wake::pair()
}
pub(crate) fn pending(e: &io::Error) -> bool {
    e.raw_os_error() == Some(libc::EINPROGRESS)
}
pub(crate) fn receive(s: &Socket, bytes: &mut [u8]) -> io::Result<(usize, Option<SocketAddr>)> {
    use rustix::net::{recvfrom, RecvFlags};
    let (n, _, peer) = recvfrom(s, bytes, RecvFlags::DONTWAIT)?;
    Ok((n, peer.and_then(|p| SocketAddr::try_from(p).ok())))
}
pub(crate) fn disconnect(s: &Socket) -> io::Result<()> {
    Ok(rustix::net::connect_unspec(s)?)
}
// Selector、限时读写和 finishConnect 共用同一套等待逻辑。中断后只等剩下的时间。
pub(crate) fn wait(fds: &mut [PollFd<'_>], millis: i64) -> io::Result<()> {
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

pub(crate) fn socket(s: Wake) -> Socket {
    Socket::from(std::os::fd::OwnedFd::from(s))
}
