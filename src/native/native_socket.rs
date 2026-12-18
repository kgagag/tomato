use std::{
    io::Write,
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    time::Duration,
};

use super::native_io::{byte_range, io_error, pop_ref, BlockingIo, IoResult};
use crate::{
    common::{
        error::{Exception, IOErrorKind, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::Int,
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};

fn closed() -> Exception {
    Exception::io_error(IOErrorKind::NotConnected, "Socket closed", None)
}

fn port(frame: &mut StackFrame) -> Result<u16, Throwable> {
    u16::try_from(frame.pop_int()?)
        .map_err(|_| Exception::IllegalArgumentException("Invalid port".into()).into())
}

pub fn server(frame: &mut StackFrame, heap: &mut Heap, op: &str) -> Result<(), Throwable> {
    match op {
        "bind0" => {
            let port = port(frame)?;
            let id = pop_ref(frame)?;
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(io_error)?;
            let bound = listener.local_addr().map_err(io_error)?;
            heap.listeners.insert(id, listener);
            frame.op_stack.push(Int(bound.port().into()));
        }
        "accept0" => {
            let peer = pop_ref(frame)?;
            let id = pop_ref(frame)?;
            let listener = heap.listeners.get(&id).ok_or_else(closed)?;
            let listener = listener.try_clone().map_err(io_error)?;
            BlockingIo::defer_socket(frame, move || {
                let (stream, remote) = listener.accept()?;
                Ok(IoResult::Connected(peer, stream, remote.port()))
            });
        }
        "close0" => {
            heap.listeners.remove(&pop_ref(frame)?);
        }
        _ => unreachable!(),
    }
    Ok(())
}

pub fn lookup(frame: &mut StackFrame, heap: &Heap, space: &Metaspace) -> Result<(), Throwable> {
    let dst = pop_ref(frame)?;
    let size = heap.get_array_length(dst) as usize;
    let host = String::from_utf16_lossy(&java::string_units(pop_ref(frame)?, heap, space)?);
    BlockingIo::defer(frame, move || {
        let mut addresses = (host.as_str(), 0).to_socket_addrs()?.collect::<Vec<_>>();
        addresses.sort_by_key(|a| a.is_ipv6());
        let mut bytes = Vec::new();
        for addr in addresses {
            match addr.ip() {
                std::net::IpAddr::V4(ip) => {
                    bytes.push(4);
                    bytes.extend(ip.octets());
                }
                std::net::IpAddr::V6(ip) => {
                    bytes.push(16);
                    bytes.extend(ip.octets());
                }
            }
        }
        if bytes.len() > size {
            return Ok(IoResult::Byte(0));
        }
        Ok(IoResult::Bytes(dst, 0, bytes))
    });
    Ok(())
}

pub fn socket(
    stack: &mut [StackFrame],
    heap: &mut Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    match op {
        "shutdown0" => {
            use std::net::Shutdown;
            let how = if frame.pop_int()? != 0 {
                Shutdown::Write
            } else {
                Shutdown::Read
            };
            let stream = heap.sockets.get(&pop_ref(frame)?).ok_or_else(closed)?;
            stream.shutdown(how).map_err(io_error)?;
        }
        "configure0" => {
            let linger = frame.pop_int()?;
            let reuse = frame.pop_int()? != 0;
            let keep_alive = frame.pop_int()? != 0;
            let no_delay = frame.pop_int()? != 0;
            let timeout = frame.pop_int()?;
            let stream = heap.sockets.get(&pop_ref(frame)?).ok_or_else(closed)?;
            let socket = socket2::SockRef::from(stream);
            let duration = (timeout > 0).then(|| Duration::from_millis(timeout as u64));
            stream.set_read_timeout(duration).map_err(io_error)?;
            stream.set_nodelay(no_delay).map_err(io_error)?;
            socket.set_keepalive(keep_alive).map_err(io_error)?;
            socket.set_reuse_address(reuse).map_err(io_error)?;
            let linger = (linger >= 0).then(|| Duration::from_secs(linger as u64));
            socket.set_linger(linger).map_err(io_error)?;
        }
        "address0" => {
            let local = frame.pop_int()? != 0;
            let stream = heap.sockets.get(&pop_ref(frame)?).ok_or_else(closed)?;
            let addr = if local {
                stream.local_addr()
            } else {
                stream.peer_addr()
            }
            .map_err(io_error)?;
            let bytes = match addr.ip() {
                std::net::IpAddr::V4(ip) => ip.octets().to_vec(),
                std::net::IpAddr::V6(ip) => ip.octets().to_vec(),
            };
            let id = heap.alloc(stack, space).basic_array(8, bytes.len() as u32, 1)? as u32;
            for (i, b) in bytes.into_iter().enumerate() {
                heap.put_basic_array_element(id, i, b.into());
            }
            stack.last_mut().unwrap().op_stack.push(crate::common::value::StackFrameValue::Reference(id));
        }
        "connect0" => {
            let timeout = frame.pop_int()?;
            let port = port(frame)?;
            let host = java::string_units(pop_ref(frame)?, heap, space)?;
            let host = String::from_utf16(&host)
                .map_err(|_| Exception::IllegalArgumentException("Invalid host".into()))?;
            let ip = host
                .parse()
                .map_err(|_| Exception::IllegalArgumentException("Invalid IP".into()))?;
            let addr = SocketAddr::new(ip, port);
            let id = pop_ref(frame)?;
            BlockingIo::defer_socket(frame, move || {
                let stream = if timeout == 0 {
                    TcpStream::connect(addr)?
                } else {
                    TcpStream::connect_timeout(&addr, Duration::from_millis(timeout as u64))?
                };
                let local = stream.local_addr()?;
                Ok(IoResult::Connected(id, stream, local.port()))
            });
        }
        "read0" => {
            let (dst, range) = byte_range(frame, heap)?;
            let id = pop_ref(frame)?;
            let stream = heap.sockets.get_mut(&id).ok_or_else(closed)?;
            if range.is_empty() {
                frame.op_stack.push(Int(0));
                return Ok(());
            }
            let stream = stream.try_clone().map_err(io_error)?;
            BlockingIo::defer_socket(frame, move || IoResult::read(stream, dst, range));
        }
        "write0" => {
            let (src, range) = byte_range(frame, heap)?;
            let id = pop_ref(frame)?;
            let bytes: Vec<u8> = range
                .map(|i| heap.get_basic_array_element(src, i).1.unwrap() as u8)
                .collect();
            let stream = heap.sockets.get_mut(&id).ok_or_else(closed)?;
            let mut stream = stream.try_clone().map_err(io_error)?;
            BlockingIo::defer_socket(frame, move || {
                stream.write_all(&bytes)?;
                Ok(IoResult::Written)
            });
        }
        "close0" => {
            if let Some(stream) = heap.sockets.remove(&pop_ref(frame)?) {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
