use std::{
    io::Write,
    net::{Ipv4Addr, TcpListener, TcpStream},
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
    u16::try_from(frame.popi64())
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
            BlockingIo::defer(frame, move || {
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

pub fn socket(
    frame: &mut StackFrame,
    heap: &mut Heap,
    space: &Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    match op {
        "connect0" => {
            let port = port(frame)?;
            let host = java::string_units(pop_ref(frame)?, heap, space)?;
            let host = String::from_utf16(&host)
                .map_err(|_| Exception::IllegalArgumentException("Invalid host".into()))?;
            let id = pop_ref(frame)?;
            BlockingIo::defer(frame, move || {
                let stream = TcpStream::connect((host.as_str(), port))?;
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
            BlockingIo::defer(frame, move || IoResult::read(stream, dst, range));
        }
        "write0" => {
            let (src, range) = byte_range(frame, heap)?;
            let id = pop_ref(frame)?;
            let bytes: Vec<u8> = range
                .map(|i| heap.get_basic_array_element(src, i).1.unwrap() as u8)
                .collect();
            let stream = heap.sockets.get_mut(&id).ok_or_else(closed)?;
            let mut stream = stream.try_clone().map_err(io_error)?;
            BlockingIo::defer(frame, move || {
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
