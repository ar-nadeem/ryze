//! The only place that opens sockets. It talks to the local network alone:
//! other destinations are refused and packets from other sources are ignored.

use super::queue::{PopError, Queue, lock};
use crate::transport::{Error, Result};
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Loopback, private, link-local and unique-local addresses.
pub(super) fn is_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

fn not_local() -> Error {
    Error::Io("the camera address is not on the local network".into())
}

/// Splits `host` into its address and optional port. Only a host name is
/// looked up, and it is refused when any of its addresses is not local.
pub(super) fn parse_host(host: &str) -> Result<(IpAddr, Option<u16>)> {
    let bad = || Error::Io("the camera address is not valid".into());
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let (ip, port) = if let Ok(ip) = bare.parse() {
        (ip, None)
    } else if let Ok(addr) = host.parse::<SocketAddr>() {
        (addr.ip(), Some(addr.port()))
    } else {
        let (name, port) = match host.split_once(':') {
            Some((name, port)) => (name, Some(port.parse().map_err(|_| bad())?)),
            None => (host, None),
        };
        // "192.168.1.999" is a mistyped address, not a name to look up.
        let last = name.rsplit('.').next().unwrap_or_default();
        if last.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let addrs = (name, 0)
            .to_socket_addrs()
            .map_err(|_| Error::Io("the camera's host name was not found".into()))?;
        (pick(addrs.map(|a| a.ip()))?, port)
    };
    if !is_local(ip) {
        return Err(not_local());
    }
    Ok((ip.to_canonical(), port.filter(|&p| p != 0)))
}

/// The first of a name's addresses, IPv4 before IPv6, if all are local.
fn pick(addrs: impl Iterator<Item = IpAddr>) -> Result<IpAddr> {
    let mut addrs: Vec<IpAddr> = addrs.collect();
    if !addrs.iter().all(|&ip| is_local(ip)) {
        return Err(not_local());
    }
    addrs.sort_by_key(|ip| ip.is_ipv6());
    let none = || Error::Io("the camera's host name was not found".into());
    addrs.first().copied().ok_or_else(none)
}

/// The sender of a packet, or `None` when it is not on the local network.
fn accept(from: SocketAddr) -> Option<SocketAddr> {
    is_local(from.ip()).then(|| SocketAddr::new(from.ip().to_canonical(), from.port()))
}

/// Datagrams waiting to be read, at most about 10 MB.
const UNREAD: usize = 8192;

type Datagram = (Vec<u8>, SocketAddr);

/// A UDP socket with a thread that reads it.
///
/// Waiting happens on the queue, never on the socket: on Windows, a receive
/// that times out can lose a datagram that arrives at that moment. A test
/// lost one in 50 timeouts.
pub(super) struct Udp {
    socket: Arc<UdpSocket>,
    unread: Arc<Queue<Datagram>>,
    /// Why the reader ended, if it was not told to.
    error: Arc<Mutex<Option<Error>>>,
    closing: Arc<AtomicBool>,
}

impl Udp {
    /// A socket on any free port that can reach `peer`.
    pub fn open(peer: IpAddr) -> Result<Udp> {
        let any = match peer {
            // Bound to loopback, a loopback peer needs no firewall prompt.
            ip if ip.is_loopback() => ip,
            IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
            IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
        };
        let socket = UdpSocket::bind((any, 0))?;
        // A keyframe arrives as a burst; the default buffer loses part of it.
        // The system may allow less, which is no reason to fail.
        let _ = socket2::SockRef::from(&socket).set_recv_buffer_size(2 * 1024 * 1024);
        let udp = Udp {
            socket: Arc::new(socket),
            unread: Arc::new(Queue::new(UNREAD)),
            error: Arc::default(),
            closing: Arc::default(),
        };
        std::thread::spawn({
            let (socket, unread) = (udp.socket.clone(), udp.unread.clone());
            let (error, closing) = (udp.error.clone(), udp.closing.clone());
            move || {
                if let Err(e) = read_all(&socket, &unread, &closing) {
                    *lock(&error) = Some(e);
                }
                unread.close();
            }
        });
        Ok(udp)
    }

    pub fn allow_broadcast(&self) -> Result<()> {
        Ok(self.socket.set_broadcast(true)?)
    }

    pub fn send(&self, data: &[u8], to: SocketAddr) -> Result<()> {
        if !is_local(to.ip()) {
            return Err(not_local());
        }
        self.socket.send_to(data, to)?;
        Ok(())
    }

    /// The next packet from the local network, or `None` at `until`.
    pub fn recv(&self, until: Instant) -> Result<Option<Datagram>> {
        if Instant::now() >= until {
            return Ok(None);
        }
        match self.unread.pop(Some(until)) {
            Ok(datagram) => Ok(Some(datagram)),
            Err(PopError::Timeout) => Ok(None),
            Err(PopError::Closed) => Err(lock(&self.error).clone().unwrap_or(Error::Closed)),
        }
    }
}

impl Drop for Udp {
    /// Wakes the reader with a datagram to itself, so that it ends.
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Release);
        if let Ok(mut own) = self.socket.local_addr() {
            if own.ip().is_unspecified() {
                own.set_ip(match own {
                    SocketAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                    SocketAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
                });
            }
            let _ = self.socket.send_to(&[0], own);
        }
    }
}

fn read_all(socket: &UdpSocket, unread: &Queue<Datagram>, closing: &AtomicBool) -> Result<()> {
    // Large enough for any datagram, so none is cut or refused for its size.
    let mut buf = vec![0; 65536];
    loop {
        let res = socket.recv_from(&mut buf);
        if closing.load(Ordering::Acquire) {
            return Ok(());
        }
        match res {
            Ok((n, from)) => {
                if let Some(from) = accept(from) {
                    unread.push((buf[..n].to_vec(), from));
                }
            }
            // Windows reports here that an earlier packet met a closed port
            // (ConnectionReset) or ran out of hops (WSAENETRESET).
            Err(e) if e.raw_os_error() == Some(10052) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::Interrupted | ErrorKind::ConnectionReset
                ) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// A socket and the camera at the other end. The camera may move to another
/// port at any time; the reader follows it while writers send.
pub(super) struct Peer {
    pub udp: Udp,
    addr: Mutex<SocketAddr>,
}

impl Peer {
    pub fn new(udp: Udp, addr: SocketAddr) -> Self {
        Peer {
            udp,
            addr: Mutex::new(addr),
        }
    }

    pub fn addr(&self) -> SocketAddr {
        *lock(&self.addr)
    }

    pub fn set_addr(&self, addr: SocketAddr) {
        *lock(&self.addr) = addr;
    }

    pub fn send(&self, data: &[u8]) -> Result<()> {
        self.udp.send(data, self.addr())
    }

    /// The next packet of at least 16 bytes from the camera's IP address.
    pub fn recv(&self, until: Instant) -> Result<Option<Datagram>> {
        loop {
            match self.udp.recv(until)? {
                Some((data, from)) if from.ip() != self.addr().ip() || data.len() < 16 => {}
                other => return Ok(other),
            }
        }
    }

    /// Sends `requests` now and every second until `accept` takes a reply.
    /// They go to the camera and to `also`.
    pub fn send_and_wait<T>(
        &self,
        requests: &[Vec<u8>],
        also: &[SocketAddr],
        deadline: Instant,
        mut accept: impl FnMut(&[u8], SocketAddr) -> Option<T>,
    ) -> Result<T> {
        while Instant::now() < deadline {
            for request in requests {
                // While the network comes back, sending fails for a moment.
                let _ = self.send(request);
                for &to in also {
                    let _ = self.udp.send(request, to);
                }
            }
            let until = deadline.min(Instant::now() + Duration::from_secs(1));
            while let Some((data, from)) = self.recv(until)? {
                if let Some(reply) = accept(&data, from) {
                    return Ok(reply);
                }
            }
        }
        Err(Error::Timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.50",
            "169.254.3.4",
            "::1",
            "fe80::1",
            "fd12::1",
            "::ffff:192.168.1.50",
        ] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "172.32.0.1",
            "192.169.0.1",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "2001:4860:4860::8888",
            "ff02::1",
            "::",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn hosts() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(parse_host("192.168.1.5"), Ok((ip("192.168.1.5"), None)));
        assert_eq!(
            parse_host("192.168.1.5:99"),
            Ok((ip("192.168.1.5"), Some(99)))
        );
        assert_eq!(parse_host("[fe80::1]:99"), Ok((ip("fe80::1"), Some(99))));
        assert_eq!(parse_host("fd00::1"), Ok((ip("fd00::1"), None)));
        for bad in [
            "8.8.8.8",
            "8.8.8.8:10001",
            "[2001:db8::1]:5",
            "",
            ":1",
            "192.168.1.999",
        ] {
            assert!(matches!(parse_host(bad), Err(Error::Io(_))), "{bad}");
        }
        assert!(parse_host("localhost").unwrap().0.is_loopback());
    }

    #[test]
    fn names_need_every_address_local() {
        let ips = |s: &[&str]| pick(s.iter().map(|s| s.parse().unwrap()));
        assert_eq!(ips(&["::1", "10.0.0.1"]), Ok("10.0.0.1".parse().unwrap()));
        assert_eq!(ips(&["10.0.0.1", "8.8.8.8"]), Err(not_local()));
        assert!(ips(&[]).is_err());
    }

    #[test]
    fn replies_from_other_networks_are_ignored() {
        let accept = |s: &str| super::accept(s.parse().unwrap()).map(|a| a.to_string());
        assert_eq!(accept("8.8.8.8:32761"), None);
        assert_eq!(accept("[2001:db8::1]:1"), None);
        assert_eq!(accept("10.0.0.9:5").as_deref(), Some("10.0.0.9:5"));
        assert_eq!(accept("[::ffff:10.0.0.9]:5").as_deref(), Some("10.0.0.9:5"));
    }

    #[test]
    fn socket_refuses_other_networks() {
        let udp = Udp::open("127.0.0.1".parse().unwrap()).unwrap();
        let far = "8.8.8.8:53".parse().unwrap();
        assert_eq!(udp.send(b"x", far), Err(not_local()));
    }

    // Windows turns a packet to a closed port into a read error.
    #[test]
    fn recv_waits_out_closed_ports() {
        let loopback = "127.0.0.1".parse().unwrap();
        let dead = UdpSocket::bind((loopback, 0))
            .unwrap()
            .local_addr()
            .unwrap();
        let udp = Udp::open(loopback).unwrap();
        udp.send(b"x", dead).unwrap();
        let start = Instant::now();
        let got = udp.recv(start + Duration::from_millis(100));
        assert_eq!(got, Ok(None));
        assert!(start.elapsed() >= Duration::from_millis(100));
    }

    // Datagrams that arrive just when a wait ends must not get lost.
    #[test]
    fn short_waits_lose_nothing() {
        let udp = Udp::open("127.0.0.1".parse().unwrap()).unwrap();
        let to = udp.socket.local_addr().unwrap();
        let sender = std::thread::spawn(move || {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            for i in 0..1000u64 {
                std::thread::sleep(Duration::from_micros(i * 7919 % 2000));
                socket.send_to(&[1], to).unwrap();
            }
        });
        let mut got = 0;
        let end = Instant::now() + Duration::from_secs(20);
        while got < 1000 && Instant::now() < end {
            let next = udp.recv(Instant::now() + Duration::from_millis(1));
            got += usize::from(next.unwrap().is_some());
        }
        sender.join().unwrap();
        assert_eq!(got, 1000);
    }

    #[test]
    fn dropping_frees_the_port() {
        let udp = Udp::open("127.0.0.1".parse().unwrap()).unwrap();
        let addr = udp.socket.local_addr().unwrap();
        drop(udp);
        let end = Instant::now() + Duration::from_secs(5);
        while UdpSocket::bind(addr).is_err() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
