//! Looking at a program's sockets the way Windows sees them, to check for
//! ourselves that nothing is bound outside the VPN.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows_sys::Win32::Foundation::NO_ERROR;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    TcpListen,
    TcpConn,
    Udp,
}

#[derive(Clone, Debug)]
pub struct Sock {
    pub kind: Kind,
    pub local: IpAddr,
    pub port: u16,
}

fn table(tcp: bool, family: u16) -> Option<Vec<u8>> {
    let mut size: u32 = 64 * 1024;
    for _ in 0..6 {
        let mut buf = vec![0u8; size as usize];
        let r = unsafe {
            if tcp {
                GetExtendedTcpTable(buf.as_mut_ptr() as _, &mut size, 0, family as u32, TCP_TABLE_OWNER_PID_ALL, 0)
            } else {
                GetExtendedUdpTable(buf.as_mut_ptr() as _, &mut size, 0, family as u32, UDP_TABLE_OWNER_PID, 0)
            }
        };
        if r == NO_ERROR {
            if size as usize > buf.len() { return None; }
            buf.truncate(size as usize);
            return Some(buf);
        }
        if r != windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER || size > 64 << 20 {
            return None;
        }
        size = size.max(1024);
    }
    None
}

/// Rows of a MIB table: a u32 count followed by the rows.
fn rows<T: Copy>(buf: &[u8]) -> Option<Vec<T>> {
    if buf.len() < 4 {
        return None;
    }
    let n = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let align = std::mem::align_of::<T>().max(4);
    let start = align; // rows start at the first aligned offset after the count
    let need = start.checked_add(n.checked_mul(std::mem::size_of::<T>())?)?;
    if need > buf.len() {
        return None;
    }
    Some((0..n)
        .map(|i| unsafe { std::ptr::read_unaligned(buf.as_ptr().add(start + i * std::mem::size_of::<T>()) as *const T) })
        .collect())
}

fn port(p: u32) -> u16 {
    u16::from_be(p as u16)
}

/// All sockets owned by `pid`.
pub fn of_process(pid: u32) -> Option<Vec<Sock>> {
    let mut out = Vec::new();
    for r in rows::<MIB_TCPROW_OWNER_PID>(&table(true, AF_INET)?)? {
        if r.dwOwningPid == pid {
            out.push(Sock {
                kind: if r.dwState == 2 { Kind::TcpListen } else { Kind::TcpConn },
                local: IpAddr::V4(Ipv4Addr::from(u32::from_be(r.dwLocalAddr))),
                port: port(r.dwLocalPort),
            });
        }
    }
    for r in rows::<MIB_TCP6ROW_OWNER_PID>(&table(true, AF_INET6)?)? {
        if r.dwOwningPid == pid {
            out.push(Sock {
                kind: if r.dwState == 2 { Kind::TcpListen } else { Kind::TcpConn },
                local: IpAddr::V6(Ipv6Addr::from(r.ucLocalAddr)),
                port: port(r.dwLocalPort),
            });
        }
    }
    for r in rows::<MIB_UDPROW_OWNER_PID>(&table(false, AF_INET)?)? {
        if r.dwOwningPid == pid {
            out.push(Sock {
                kind: Kind::Udp,
                local: IpAddr::V4(Ipv4Addr::from(u32::from_be(r.dwLocalAddr))),
                port: port(r.dwLocalPort),
            });
        }
    }
    for r in rows::<MIB_UDP6ROW_OWNER_PID>(&table(false, AF_INET6)?)? {
        if r.dwOwningPid == pid {
            out.push(Sock {
                kind: Kind::Udp,
                local: IpAddr::V6(Ipv6Addr::from(r.ucLocalAddr)),
                port: port(r.dwLocalPort),
            });
        }
    }
    Some(out)
}

#[cfg(test)]
#[test]
fn empty_is_different_from_unreadable() {
    assert_eq!(rows::<u32>(&[0; 4]), Some(Vec::new()));
    assert_eq!(rows::<u32>(&[]), None);
    assert_eq!(rows::<u32>(&[1, 0, 0, 0]), None);
    assert_eq!(rows::<u32>(&[1, 0, 0, 0, 7, 0, 0, 0]), Some(vec![7]));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Vpn,
    Loopback,
    Outside,
}

pub fn classify(s: &Sock, vpn: &[IpAddr]) -> Where {
    if vpn.contains(&s.local) {
        Where::Vpn
    } else if s.local.is_loopback() {
        Where::Loopback
    } else {
        // Includes 0.0.0.0 and ::, which would mean "any connection".
        Where::Outside
    }
}
