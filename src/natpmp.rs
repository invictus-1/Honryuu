//! Asking the VPN for a forwarded port over NAT-PMP (RFC 6886), the way Proton
//! documents it: gateway 10.2.0.1, 60-second leases, UDP and TCP asked
//! separately, renewed well before the lease runs out.
//!
//! Every packet goes out of a socket bound to the VPN's own address and pinned
//! to the VPN adapter, so it can't leave any other way.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::os::windows::io::AsRawSocket;
use std::time::Duration;

use crate::view::Leaving;
use windows_sys::Win32::Networking::WinSock::{setsockopt, IPPROTO_IP, IP_UNICAST_IF, SOCKET};

pub const LEASE_SECONDS: u32 = 60;

/// Longest wait for an answer before looking whether it's time to stop.
pub const SLICE: Duration = Duration::from_millis(100);

/// A UDP socket that can only use the given adapter.
pub fn vpn_udp_socket(local: Ipv4Addr, if_index: u32) -> std::io::Result<UdpSocket> {
    let s = UdpSocket::bind(SocketAddrV4::new(local, 0))?;
    // IP_UNICAST_IF takes the adapter number in network byte order.
    let idx: u32 = if_index.to_be();
    let r = unsafe {
        setsockopt(
            s.as_raw_socket() as SOCKET,
            IPPROTO_IP,
            IP_UNICAST_IF,
            &idx as *const u32 as *const u8,
            4,
        )
    };
    if r != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(s)
}

/// A TCP connection that can only use the given adapter: bound to its address, pinned to it, and
/// given up after `wait`. For the few things Honryuu itself fetches (updates), never past the VPN.
pub fn vpn_tcp(local: Ipv4Addr, if_index: u32, to: SocketAddrV4, wait: Duration) -> std::io::Result<std::net::TcpStream> {
    use std::os::windows::io::FromRawSocket;
    use windows_sys::Win32::Networking::WinSock::*;
    let addr = |a: SocketAddrV4| SOCKADDR_IN {
        sin_family: AF_INET,
        sin_port: a.port().to_be(),
        sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes(a.ip().octets()) } },
        sin_zero: [0; 8],
    };
    let last = || std::io::Error::from_raw_os_error(unsafe { WSAGetLastError() });
    unsafe {
        let mut data = std::mem::zeroed::<WSADATA>();
        if WSAStartup(0x0202, &mut data) != 0 {
            return Err(last());
        }
        // Never cleaned up again: that could pull Winsock away from under the rest of the program.
        let s = WSASocketW(AF_INET as i32, SOCK_STREAM, IPPROTO_TCP, std::ptr::null(), 0, WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT);
        if s == INVALID_SOCKET {
            return Err(last());
        }
        // From here on it's closed with the stream, also on the way out with an error.
        let stream = std::net::TcpStream::from_raw_socket(s as _);
        let idx: u32 = if_index.to_be();
        let here = addr(SocketAddrV4::new(local, 0));
        let there = addr(to);
        let size = std::mem::size_of::<SOCKADDR_IN>() as i32;
        if setsockopt(s, IPPROTO_IP, IP_UNICAST_IF, &idx as *const u32 as *const u8, 4) != 0 || bind(s, &here as *const _ as *const SOCKADDR, size) != 0 {
            return Err(last());
        }
        stream.set_nonblocking(true)?;
        if connect(s, &there as *const _ as *const SOCKADDR, size) != 0 && WSAGetLastError() != WSAEWOULDBLOCK {
            return Err(last());
        }
        let mut write = FD_SET { fd_count: 1, fd_array: [0; 64] };
        let mut fail = FD_SET { fd_count: 1, fd_array: [0; 64] };
        write.fd_array[0] = s;
        fail.fd_array[0] = s;
        let t = TIMEVAL { tv_sec: wait.as_secs() as i32, tv_usec: wait.subsec_micros() as i32 };
        match select(0, std::ptr::null_mut(), &mut write, &mut fail, &t) {
            0 => return Err(std::io::ErrorKind::TimedOut.into()),
            n if n < 0 => return Err(last()),
            _ => {}
        }
        if let Some(e) = stream.take_error()? {
            return Err(e);
        }
        if fail.fd_count != 0 {
            return Err(std::io::ErrorKind::ConnectionRefused.into());
        }
        stream.set_nonblocking(false)?;
        Ok(stream)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Udp = 1,
    Tcp = 2,
}

#[derive(Clone, Copy, Debug)]
pub struct Mapping {
    pub public_port: u16,
    /// Where the VPN says it delivers visitors. 0 or the public port is right.
    pub private_port: u16,
    pub lifetime: u32,
    pub epoch: u32,
}

#[derive(Debug)]
pub enum Error {
    NoAnswer,
    Refused(u16),
    Socket(std::io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoAnswer => write!(f, "no answer from the VPN gateway"),
            Error::Refused(c) => write!(f, "the VPN gateway refused (code {c})"),
            Error::Socket(e) => write!(f, "socket error: {e}"),
        }
    }
}

/// Sends `req` and waits for a matching answer, retrying with growing waits
/// (0.25 + 0.5 + 1 + 2 s). Anything that isn't a well-formed answer from the
/// gateway itself is ignored.
fn exchange(sock: &UdpSocket, gw: Ipv4Addr, req: &[u8], want_op: u8, want_len: usize, leaving: &Leaving) -> Result<Vec<u8>, Error> {
    let to = SocketAddr::V4(SocketAddrV4::new(gw, 5351));
    let mut wait = Duration::from_millis(250);
    for _ in 0..4 {
        // Once it's over nothing more goes out, not even the first try.
        if leaving.asked() {
            return Err(Error::NoAnswer);
        }
        sock.send_to(req, to).map_err(Error::Socket)?;
        let deadline = std::time::Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if leaving.asked() {
                return Err(Error::NoAnswer);
            }
            if left.is_zero() {
                break;
            }
            sock.set_read_timeout(Some(left.min(SLICE))).map_err(Error::Socket)?;
            let mut buf = [0u8; 64];
            match sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    if from != to || n < want_len || buf[0] != 0 || buf[1] != want_op {
                        continue;
                    }
                    let code = u16::from_be_bytes([buf[2], buf[3]]);
                    if code != 0 {
                        return Err(Error::Refused(code));
                    }
                    return Ok(buf[..n].to_vec());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => continue,
                // Windows reports an earlier "port unreachable" this way; just try again.
                Err(e) if e.raw_os_error() == Some(10054) => continue,
                Err(e) => return Err(Error::Socket(e)),
            }
        }
        wait *= 2;
    }
    Err(Error::NoAnswer)
}

/// `private` is the port on this PC where the VPN should deliver visitors;
/// 0 means "the same number as the public one" (Proton's documented form,
/// `natpmpc -a 1 0 udp 60`). The public port is picked by Proton; renewing
/// gives the same one while the connection lives.
fn map_request(proto: Proto, private: u16) -> [u8; 12] {
    let mut req = [0u8; 12];
    req[1] = proto as u8;
    req[4..6].copy_from_slice(&private.to_be_bytes());
    req[6..8].copy_from_slice(&1u16.to_be_bytes()); // public
    req[8..12].copy_from_slice(&LEASE_SECONDS.to_be_bytes());
    req
}

/// Asks for (or renews) a mapping.
pub fn map(sock: &UdpSocket, gw: Ipv4Addr, proto: Proto, private: u16, leaving: &Leaving) -> Result<Mapping, Error> {
    let req = map_request(proto, private);
    let r = exchange(sock, gw, &req, 128 + proto as u8, 16, leaving)?;
    let epoch = u32::from_be_bytes([r[4], r[5], r[6], r[7]]);
    let private_port = u16::from_be_bytes([r[8], r[9]]);
    let public_port = u16::from_be_bytes([r[10], r[11]]);
    let lifetime = u32::from_be_bytes([r[12], r[13], r[14], r[15]]);
    if public_port == 0 || lifetime == 0 {
        return Err(Error::Refused(0));
    }
    Ok(Mapping { public_port, private_port, lifetime, epoch })
}

/// Gives a port back, so that the next start gets one at once. One try only:
/// it would run out after a minute anyway.
pub fn give_back(sock: &UdpSocket, gw: Ipv4Addr, proto: Proto, private: u16) {
    let mut req = map_request(proto, private);
    req[6..12].fill(0); // no port, for no time
    let _ = sock.send_to(&req, SocketAddr::V4(SocketAddrV4::new(gw, 5351)));
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = sock.recv_from(&mut [0u8; 64]);
}

/// The VPN's public address, as the gateway sees it.
pub fn public_address(sock: &UdpSocket, gw: Ipv4Addr, leaving: &Leaving) -> Result<Ipv4Addr, Error> {
    let r = exchange(sock, gw, &[0, 0], 128, 12, leaving)?;
    Ok(Ipv4Addr::new(r[8], r[9], r[10], r[11]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pinned_connection_goes_only_where_it_may() {
        use std::io::{Read, Write};
        let home = Ipv4Addr::LOCALHOST;
        let loopback = crate::adapters::list().into_iter().find(|a| a.ipv4.contains(&home)).map_or(1, |a| a.if_index);
        let l = std::net::TcpListener::bind(SocketAddrV4::new(home, 0)).unwrap();
        let to = match l.local_addr().unwrap() {
            SocketAddr::V4(a) => a,
            _ => unreachable!(),
        };
        let mut c = vpn_tcp(home, loopback, to, Duration::from_secs(2)).unwrap();
        let (mut there, from) = l.accept().unwrap();
        assert_eq!(from.ip(), std::net::IpAddr::V4(home));
        c.write_all(b"hi").unwrap();
        let mut got = [0; 2];
        there.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"hi");
        // Nobody listening: an error, soon, not a hang.
        drop(l);
        let t = std::time::Instant::now();
        assert!(vpn_tcp(home, loopback, to, Duration::from_secs(3)).is_err());
        assert!(t.elapsed() < Duration::from_secs(4));
        // An address this adapter doesn't have can't be used.
        assert!(vpn_tcp(Ipv4Addr::new(192, 0, 2, 1), loopback, to, Duration::from_secs(1)).is_err());
    }
    #[test]
    fn request_as_proton_documents_it() {
        assert_eq!(map_request(Proto::Tcp, 0), [0, 2, 0, 0, 0, 0, 0, 1, 0, 0, 0, 60]);
        assert_eq!(map_request(Proto::Tcp, 0x1234)[4..8], [0x12, 0x34, 0, 1]);
        assert_eq!(map_request(Proto::Udp, 0)[1], 1);
    }

    /// Right after a wake the gateway is silent. That must not hold up closing.
    #[test]
    fn closing_ends_the_wait() {
        let (sock, leaving) = (UdpSocket::bind("127.0.0.1:0").unwrap(), Leaving::default());
        let other = leaving.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            other.say(false);
        });
        let start = std::time::Instant::now();
        assert!(matches!(map(&sock, Ipv4Addr::LOCALHOST, Proto::Udp, 1, &leaving), Err(Error::NoAnswer)));
        let first = start.elapsed();
        assert!(first > Duration::from_millis(350) && first < Duration::from_millis(1200), "{first:?}");
        assert!(crate::dns::resolve("a.example.org", Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, 1, &leaving).is_err());
        assert!(start.elapsed() - first < Duration::from_millis(300), "{:?}", start.elapsed());
    }
}
