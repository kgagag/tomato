use super::native_io::{byte_range, io_error, pop_ref, set_fd, BlockingIo, IoResult};
use crate::{
    classloader::class_loader::init_class,
    common::{
        error::{Exception, IOErrorKind, Throwable},
        stack_frame::StackFrame,
        value::StackFrameValue::{Int, Null, Reference},
    },
    runtime::{heap::Heap, metaspace::Metaspace},
    utils::java,
};
use getifaddrs::{InterfaceFilter, InterfaceFlags};
use socket2::{Domain, Socket, Type};
use std::{
    io::Write,
    net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs},
    time::Duration,
};

fn closed() -> Exception {
    Exception::io_error(IOErrorKind::NotConnected, "Socket closed", None)
}

fn fd(heap: &Heap, space: &Metaspace, owner: u32) -> Result<u32, Throwable> {
    let fields = &space.classes[space.class_id("java/net/SocketImpl")].field_info;
    heap.get_field_ptr(owner, fields["fd"].offset)
        .ok_or_else(|| closed().into())
}

pub(super) fn ip_address(heap: &Heap, space: &Metaspace, addr: u32) -> Result<IpAddr, Throwable> {
    let fields = &space.classes[space.class_id("java/net/InetAddress")].field_info;
    let holder = heap
        .get_field_ptr(addr, fields["holder"].offset)
        .ok_or_else(closed)?;
    let fields =
        &space.classes[space.class_id("java/net/InetAddress$InetAddressHolder")].field_info;
    if heap.get_field_i32(holder, fields["family"].offset) == 1 {
        return Ok(IpAddr::V4(Ipv4Addr::from(
            heap.get_field_i32(holder, fields["address"].offset) as u32,
        )));
    }
    let class = heap.get_object_class_id(addr as usize)? as usize;
    if space.classes[class].class_name != "java/net/Inet6Address" {
        return Err(closed().into());
    }
    let fields = &space.classes[class].field_info;
    let holder = heap
        .get_field_ptr(addr, fields["holder6"].offset)
        .ok_or_else(closed)?;
    let fields =
        &space.classes[space.class_id("java/net/Inet6Address$Inet6AddressHolder")].field_info;
    let bytes = heap
        .get_field_ptr(holder, fields["ipaddress"].offset)
        .ok_or_else(closed)?;
    let octets: [u8; 16] =
        std::array::from_fn(|i| heap.get_array_element(bytes, i).1.unwrap() as u8);
    Ok(IpAddr::from(octets))
}

pub(super) fn address(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    host: Option<u32>,
    ip: IpAddr,
) -> Result<u32, Throwable> {
    let ip = ip.to_canonical();
    let owner = if ip.is_ipv4() {
        "java/net/Inet4Address"
    } else {
        "java/net/Inet6Address"
    };
    let class = init_class(&owner.into(), stack, heap, space)?.id;
    let id = heap.alloc(stack, space).object(class)? as u32;
    let class = init_class(
        &"java/net/InetAddress$InetAddressHolder".into(),
        stack,
        heap,
        space,
    )?
    .id;
    let holder = heap.alloc(stack, space).object(class)? as u32;
    heap.put_field_reference(
        id,
        space.classes[space.class_id("java/net/InetAddress")].field_info["holder"].offset,
        holder,
    );
    let fields = &space.classes[class].field_info;
    if let Some(host) = host {
        for key in ["hostName", "originalHostName"] {
            if let Some(f) = fields.get(key) {
                heap.put_field_reference(holder, f.offset, host);
            }
        }
    }
    match ip {
        IpAddr::V4(ip) => {
            heap.put_field_i32(holder, fields["family"].offset, 1);
            heap.put_field_i32(holder, fields["address"].offset, u32::from(ip) as i32);
        }
        IpAddr::V6(ip) => {
            heap.put_field_i32(holder, fields["family"].offset, 2);
            let class = init_class(
                &"java/net/Inet6Address$Inet6AddressHolder".into(),
                stack,
                heap,
                space,
            )?
            .id;
            let h6 = heap.alloc(stack, space).object(class)? as u32;
            let bytes = heap.alloc(stack, space).basic_array(8, 16, 1)? as u32;
            for (i, n) in ip.octets().into_iter().enumerate() {
                heap.put_array_element(bytes, i, n.into());
            }
            heap.put_field_reference(
                h6,
                space.classes[class].field_info["ipaddress"].offset,
                bytes,
            );
            heap.put_field_reference(
                id,
                space.classes[space.class_id(owner)].field_info["holder6"].offset,
                h6,
            );
        }
    }
    Ok(id)
}

pub(super) fn network_interfaces(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
) -> Result<(), Throwable> {
    // 同一网卡可以有多个 IPv4 和 IPv6 地址，按系统接口编号合并。
    let mut filter = InterfaceFilter::new().v4().v6();
    if op == "getByName0" {
        let name = pop_ref(stack.last_mut().unwrap())?;
        filter = filter.name(String::from_utf16_lossy(&java::string_units(
            name, heap, space,
        )?));
    }
    let interfaces = filter.collect().map_err(io_error)?;
    let class = space.class_id("java/net/NetworkInterface");
    let inet = init_class(&"java/net/InetAddress".into(), stack, heap, space)?.id;
    let binding = init_class(&"java/net/InterfaceAddress".into(), stack, heap, space)?.id;
    let all = if op == "getAll" {
        Some(heap.alloc(stack, space).reference_array(
            class as u32,
            interfaces.len() as u32,
            1,
            12,
        )? as u32)
    } else {
        None
    };
    let children = heap
        .alloc(stack, space)
        .reference_array(class as u32, 0, 1, 12)? as u32;
    for (i, (index, interface)) in interfaces.into_iter().enumerate() {
        let id = heap.alloc(stack, space).object(class)? as u32;
        let name = java::create_string_object(interface.name, stack, heap, space)?;
        let addresses: Vec<_> = interface
            .address
            .iter()
            .flatten()
            .filter_map(|network| Some((network, network.ip_addr()?)))
            .collect();
        let len = addresses.len() as u32;
        let addrs = heap
            .alloc(stack, space)
            .reference_array(inet as u32, len, 1, 12)? as u32;
        let bindings = heap
            .alloc(stack, space)
            .reference_array(binding as u32, len, 1, 12)? as u32;
        let fields = &space.classes[class].field_info;
        heap.put_field_reference(id, fields["name"].offset, name);
        heap.put_field_reference(id, fields["displayName"].offset, name);
        heap.put_field_i32(id, fields["index"].offset, index as i32);
        heap.put_field_reference(id, fields["addrs"].offset, addrs);
        heap.put_field_reference(id, fields["bindings"].offset, bindings);
        heap.put_field_reference(id, fields["childs"].offset, children);

        for (j, (network, addr)) in addresses.into_iter().enumerate() {
            let ip = address(stack, heap, space, None, addr)?;
            let entry = heap.alloc(stack, space).object(binding)? as u32;
            let prefix = match network.netmask() {
                Some(IpAddr::V4(mask)) => u32::from(mask).leading_ones() as i16,
                Some(IpAddr::V6(mask)) => u128::from(mask).leading_ones() as i16,
                None => -1,
            };
            let fields = &space.classes[binding].field_info;
            heap.put_field_reference(entry, fields["address"].offset, ip);
            heap.put_field_i16(entry, fields["maskLength"].offset, prefix);
            if interface.flags.contains(InterfaceFlags::BROADCAST) {
                if let Some(ip @ IpAddr::V4(_)) = network.associated_address() {
                    let offset = fields["broadcast"].offset;
                    let broadcast = address(stack, heap, space, None, ip)?;
                    heap.put_field_reference(entry, offset, broadcast);
                }
            }
            heap.put_array_element(addrs, j, ip.into());
            heap.put_array_element(bindings, j, entry.into());
        }
        if let Some(array) = all {
            heap.put_array_element(array, i, id.into());
        } else {
            stack.last_mut().unwrap().op_stack.push(Reference(id));
            return Ok(());
        }
    }
    stack
        .last_mut()
        .unwrap()
        .op_stack
        .push(all.map_or(Null, Reference));
    Ok(())
}

pub(super) fn hardware_address(
    stack: &mut [StackFrame],
    heap: &mut Heap,
    space: &Metaspace,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    let index = frame.pop_int()? as u32;
    let name = String::from_utf16_lossy(&java::string_units(pop_ref(frame)?, heap, space)?);
    frame.pop_reference()?; // JDK 8 还传入可选的 IPv4 地址，系统可直接按网卡编号查询。
    let mut matches = InterfaceFilter::new()
        .index(index)
        .mac()
        .get()
        .map_err(io_error)?;
    let mac = matches
        .find(|nic| nic.name == name)
        .and_then(|nic| nic.address.mac_addr());
    let value = if let Some(bytes) = mac {
        let array = heap
            .alloc(stack, space)
            .basic_array(8, bytes.len() as u32, 1)? as u32;
        for (i, byte) in bytes.into_iter().enumerate() {
            heap.put_basic_array_element(array, i, byte.into());
        }
        Reference(array)
    } else {
        Null
    };
    stack.last_mut().unwrap().op_stack.push(value);
    Ok(())
}

pub(super) fn addresses(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    host: u32,
    ips: Vec<IpAddr>,
) -> Result<(), Throwable> {
    if ips.is_empty() {
        return Err(Exception::UnknownHostException(String::from_utf16_lossy(
            &java::string_units(host, heap, space)?,
        ))
        .into());
    }
    let class = space.class_id("java/net/InetAddress") as u32;
    let array = heap
        .alloc(stack, space)
        .reference_array(class, ips.len() as u32, 1, 12)? as u32;
    for (i, ip) in ips.into_iter().enumerate() {
        let addr = address(stack, heap, space, Some(host), ip)?;
        heap.put_array_element(array, i, addr.into());
    }
    stack.last_mut().unwrap().op_stack.push(Reference(array));
    Ok(())
}

pub(super) fn connected(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    owner: u32,
    stream: Socket,
) -> Result<(), Throwable> {
    let local = stream
        .local_addr()
        .map_err(io_error)?
        .as_socket()
        .ok_or_else(closed)?;
    let peer = stream
        .peer_addr()
        .map_err(io_error)?
        .as_socket()
        .ok_or_else(closed)?;
    let id = fd(heap, space, owner)?;
    let fields = &space.classes[space.class_id("java/net/SocketImpl")].field_info;
    heap.put_field_i32(owner, fields["localport"].offset, local.port().into());
    heap.put_field_i32(owner, fields["port"].offset, peer.port().into());
    let offset = fields["address"].offset;
    if !heap.sockets.lock().unwrap().contains_key(&id)
        || heap.get_field_ptr(owner, offset).is_none()
    {
        let addr = address(stack, heap, space, None, peer.ip())?;
        heap.put_field_reference(owner, offset, addr);
    }
    set_fd(heap, space, id, true);
    heap.sockets.lock().unwrap().insert(id, stream);
    Ok(())
}

pub fn socket(
    stack: &mut Vec<StackFrame>,
    heap: &mut Heap,
    space: &mut Metaspace,
    op: &str,
    desc: &str,
) -> Result<(), Throwable> {
    let frame = stack.last_mut().unwrap();
    match op {
        "lookupAllHostAddr" => {
            let id = pop_ref(frame)?;
            pop_ref(frame)?;
            let host = String::from_utf16_lossy(&java::string_units(id, heap, space)?);
            BlockingIo::defer(frame, move || {
                let mut ips = Vec::new();
                if let Ok(result) = (host.as_str(), 0).to_socket_addrs() {
                    for a in result {
                        if !ips.contains(&a.ip()) {
                            ips.push(a.ip());
                        }
                    }
                }
                ips.sort_by_key(IpAddr::is_ipv6);
                Ok(IoResult::Addresses(id, ips))
            });
        }
        "getHostByAddr" => {
            return Err(Exception::UnknownHostException("Reverse DNS unavailable".into()).into())
        }
        "getLocalHostName" => {
            pop_ref(frame)?;
            let name = java::create_string_object("localhost".into(), stack, heap, space)?;
            stack.last_mut().unwrap().op_stack.push(Reference(name));
        }
        "socketCreate" => {
            if frame.pop_int()? == 0 {
                return Err(Exception::UnsupportedOperationException("UDP".into()).into());
            }
            let id = fd(heap, space, pop_ref(frame)?)?;
            let s = Socket::new(Domain::IPV6, Type::STREAM, None).map_err(io_error)?;
            s.set_only_v6(false).map_err(io_error)?;
            set_fd(heap, space, id, true);
            heap.sockets.lock().unwrap().insert(id, s);
        }
        "socketBind" | "socketConnect" => {
            if desc.ends_with("IZ)V") {
                frame.pop_int()?;
            }
            let timeout = if op == "socketConnect" {
                frame.pop_int()?
            } else {
                0
            };
            let port = u16::try_from(frame.pop_int()?)
                .map_err(|_| Exception::IllegalArgumentException("Invalid port".into()))?;
            let addr = pop_ref(frame)?;
            let owner = pop_ref(frame)?;
            let mut ip = ip_address(heap, space, addr)?;
            let id = fd(heap, space, owner)?;
            let sockets = heap.sockets.lock().unwrap();
            let socket = sockets.get(&id).ok_or_else(closed)?;
            // 延续 Tomato 的本地监听范围。
            if op == "socketBind" && ip.is_unspecified() {
                ip = Ipv4Addr::LOCALHOST.into();
            }
            let ip = match ip {
                IpAddr::V4(v) => v.to_ipv6_mapped(),
                IpAddr::V6(v) => v,
            };
            let endpoint = SocketAddr::new(ip.into(), port).into();
            if op == "socketBind" {
                if !ip.is_loopback() && !ip.to_ipv4_mapped().is_some_and(|a| a.is_loopback()) {
                    return Err(Exception::UnsupportedOperationException(
                        "Loopback bind only".into(),
                    )
                    .into());
                }
                socket.bind(&endpoint).map_err(io_error)?;
                let local = socket
                    .local_addr()
                    .map_err(io_error)?
                    .as_socket()
                    .ok_or_else(closed)?;
                let fields = &space.classes[space.class_id("java/net/SocketImpl")].field_info;
                heap.put_field_i32(owner, fields["localport"].offset, local.port().into());
            } else {
                let stream = socket.try_clone().map_err(io_error)?;
                BlockingIo::defer_socket(frame, move || {
                    if timeout > 0 {
                        stream.connect_timeout(&endpoint, Duration::from_millis(timeout as u64))?;
                    } else {
                        stream.connect(&endpoint)?;
                    }
                    Ok(IoResult::Connected(owner, stream))
                });
            }
        }
        "socketAvailable" => {
            let id = fd(heap, space, pop_ref(frame)?)?;
            let sockets = heap.sockets.lock().unwrap();
            let socket = sockets.get(&id).ok_or_else(closed)?;
            #[cfg(unix)]
            let bytes = rustix::io::ioctl_fionread(socket)
                .map_err(|e| io_error(e.into()))?
                .min(i32::MAX as u64) as i32;
            #[cfg(windows)]
            let bytes = crate::os::poll::available(socket)
                .map_err(io_error)?
                .min(i32::MAX as u32) as i32;
            frame.op_stack.push(Int(bytes));
        }
        "socketListen" => {
            let backlog = frame.pop_int()?;
            let id = fd(heap, space, pop_ref(frame)?)?;
            heap.sockets
                .lock()
                .unwrap()
                .get(&id)
                .ok_or_else(closed)?
                .listen(backlog)
                .map_err(io_error)?;
        }
        "socketAccept" => {
            let peer = pop_ref(frame)?;
            let id = fd(heap, space, pop_ref(frame)?)?;
            let listener = heap
                .sockets
                .lock()
                .unwrap()
                .get(&id)
                .ok_or_else(closed)?
                .try_clone()
                .map_err(io_error)?;
            BlockingIo::defer_socket(frame, move || {
                Ok(IoResult::Connected(peer, listener.accept()?.0))
            });
        }
        "socketRead0" | "socketWrite0" => {
            let timeout = if op == "socketRead0" {
                frame.pop_int()?
            } else {
                0
            };
            let (a, range) = byte_range(frame, heap)?;
            let id = pop_ref(frame)?;
            pop_ref(frame)?;
            let mut stream = heap
                .sockets
                .lock()
                .unwrap()
                .get(&id)
                .ok_or_else(closed)?
                .try_clone()
                .map_err(io_error)?;
            if op == "socketRead0" {
                stream
                    .set_read_timeout((timeout > 0).then(|| Duration::from_millis(timeout as u64)))
                    .map_err(io_error)?;
                BlockingIo::defer_socket(frame, move || IoResult::read(stream, a, range));
            } else {
                let bytes: Vec<u8> = heap.read_bytes(a, range)?;
                BlockingIo::defer_socket(frame, move || {
                    stream.write_all(&bytes)?;
                    Ok(IoResult::Written)
                });
            }
        }
        "socketClose0" | "socketShutdown" => {
            let how = frame.pop_int()?;
            let id = fd(heap, space, pop_ref(frame)?)?;
            if op == "socketClose0" {
                if let Some(s) = heap.sockets.lock().unwrap().remove(&id) {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                }
                set_fd(heap, space, id, false);
            } else {
                let side = if how == 0 {
                    std::net::Shutdown::Read
                } else {
                    std::net::Shutdown::Write
                };
                heap.sockets
                    .lock()
                    .unwrap()
                    .get(&id)
                    .ok_or_else(closed)?
                    .shutdown(side)
                    .map_err(io_error)?;
            }
        }
        "socketSetOption0" | "socketNativeSetOption" | "socketGetOption" => {
            let arg = frame.pop_reference()?;
            let set = op != "socketGetOption";
            let on = set && frame.pop_int()? != 0;
            let option = frame.pop_int()?;
            let id = fd(heap, space, pop_ref(frame)?)?;
            let s = heap
                .sockets
                .lock()
                .unwrap()
                .get(&id)
                .ok_or_else(closed)?
                .try_clone()
                .map_err(io_error)?;
            if set {
                let n = match arg {
                    Reference(o) if matches!(option, 128 | 4097 | 4098) => heap.get_field_i32(
                        o,
                        space.classes[space.class_id("java/lang/Integer")].field_info["value"]
                            .offset,
                    ),
                    _ => 0,
                };
                match option {
                    1 => s.set_tcp_nodelay(on),
                    4 => s.set_reuse_address(on),
                    8 => s.set_keepalive(on),
                    128 => s.set_linger(on.then(|| Duration::from_secs(n as u64))),
                    4097 => s.set_send_buffer_size(n as usize),
                    4098 => s.set_recv_buffer_size(n as usize),
                    4102 => Ok(()),
                    _ => {
                        return Err(Exception::UnsupportedOperationException(format!(
                            "Socket option {option}"
                        ))
                        .into())
                    }
                }
                .map_err(io_error)?;
            } else {
                let flag = |v| if v { 1 } else { -1 };
                let result = match option {
                    1 => flag(s.tcp_nodelay().map_err(io_error)?),
                    4 => flag(s.reuse_address().map_err(io_error)?),
                    8 => flag(s.keepalive().map_err(io_error)?),
                    128 => s
                        .linger()
                        .map_err(io_error)?
                        .map_or(-1, |t| t.as_secs() as i32),
                    4097 => s.send_buffer_size().map_err(io_error)? as i32,
                    4098 => s.recv_buffer_size().map_err(io_error)? as i32,
                    15 => {
                        let local = s
                            .local_addr()
                            .map_err(io_error)?
                            .as_socket()
                            .ok_or_else(closed)?;
                        let Reference(container) = arg else {
                            return Err(closed().into());
                        };
                        let addr = address(stack, heap, space, None, local.ip())?;
                        heap.put_field_reference(
                            container,
                            space.classes[space.class_id("java/net/InetAddressContainer")]
                                .field_info["addr"]
                                .offset,
                            addr,
                        );
                        0
                    }
                    _ => -1,
                };
                stack.last_mut().unwrap().op_stack.push(Int(result));
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
