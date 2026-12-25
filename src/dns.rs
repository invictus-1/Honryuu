//! Looking up names through the VPN, not through Windows (which might ask
//! outside the VPN). A tiny DNS client for A records only, asking the VPN's
//! own name server over a socket pinned to the VPN adapter.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

use crate::natpmp::{vpn_udp_socket, SLICE};
use crate::view::Leaving;

/// Tests ask a made-up name server of their own, never the PC's.
pub const PORT: u16 = if cfg!(test) { 45353 } else { 53 };

fn build_query(id: u16, name: &str) -> Option<Vec<u8>> {
    let mut q = Vec::with_capacity(64);
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]); // recursion desired, 1 question
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 || !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.push(0);
    q.extend_from_slice(&[0, 1, 0, 1]); // type A, class IN
    Some(q)
}

/// Whether we'd ask for this name at all.
pub fn valid_name(name: &str) -> bool {
    name.len() <= 253 && build_query(0, name).is_some()
}

/// Skips a (possibly compressed) name, returning the position after it.
fn skip_name(m: &[u8], mut pos: usize) -> Option<usize> {
    for _ in 0..128 {
        let len = *m.get(pos)? as usize;
        if len == 0 {
            return Some(pos + 1);
        }
        if len & 0xc0 == 0xc0 {
            m.get(pos + 1)?;
            return Some(pos + 2);
        }
        if len & 0xc0 != 0 {
            return None;
        }
        pos += 1 + len;
    }
    None
}

fn parse_answer(id: u16, m: &[u8]) -> Option<Vec<Ipv4Addr>> {
    if m.len() < 12 || u16::from_be_bytes([m[0], m[1]]) != id {
        return None;
    }
    let flags = u16::from_be_bytes([m[2], m[3]]);
    if flags & 0x8000 == 0 {
        return None;
    }
    if flags & 0x000f == 3 {
        return Some(Vec::new()); // a clear "no such name"
    }
    if flags & 0x000f != 0 {
        return None;
    }
    let qd = u16::from_be_bytes([m[4], m[5]]) as usize;
    let an = u16::from_be_bytes([m[6], m[7]]) as usize;
    let mut pos = 12;
    for _ in 0..qd {
        pos = skip_name(m, pos)? + 4;
    }
    let mut out = Vec::new();
    for _ in 0..an.min(64) {
        pos = skip_name(m, pos)?;
        let h = m.get(pos..pos + 10)?;
        let typ = u16::from_be_bytes([h[0], h[1]]);
        let class = u16::from_be_bytes([h[2], h[3]]);
        let rdlen = u16::from_be_bytes([h[8], h[9]]) as usize;
        let data = m.get(pos + 10..pos + 10 + rdlen)?;
        if typ == 1 && class == 1 && rdlen == 4 {
            out.push(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
        }
        pos += 10 + rdlen;
    }
    Some(out)
}

/// Apply the same public-address policy in the worker and in the window.
pub fn public_destination(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        || o[0] >= 240
        || (o[0] == 100 && o[1] & 0xc0 == 64)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && o[1] & 0xfe == 18))
}

#[cfg(test)]
#[test]
fn public_answers_only() {
    for ip in ["0.0.0.0", "127.0.0.1", "100.64.1.1", "10.0.0.1", "192.168.0.2", "169.254.1.1", "224.0.0.1", "198.18.0.1"] {
        assert!(!public_destination(ip.parse().unwrap()));
    }
    assert!(public_destination(Ipv4Addr::new(8, 8, 8, 8)));
}

/// Looks up `name` at `server` through the VPN adapter.
pub fn resolve(name: &str, server: Ipv4Addr, local: Ipv4Addr, if_index: u32, leaving: &Leaving) -> Result<Vec<Ipv4Addr>, String> {
    if leaving.asked() {
        return Err("closing".into());
    }
    let sock = vpn_udp_socket(local, if_index).map_err(|e| e.to_string())?;
    let to = SocketAddr::V4(SocketAddrV4::new(server, PORT));
    for attempt in 0..3 {
        // Once it's over nothing more goes out.
        if leaving.asked() {
            return Err("closing".into());
        }
        let id = crate::rand::u16();
        let q = build_query(id, name).ok_or("not a valid name")?;
        sock.send_to(&q, to).map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_millis(1000 << attempt);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if leaving.asked() {
                return Err("closing".into());
            }
            if left.is_zero() {
                break;
            }
            sock.set_read_timeout(Some(left.min(SLICE))).map_err(|e| e.to_string())?;
            let mut buf = [0u8; 1500];
            match sock.recv_from(&mut buf) {
                Ok((n, from)) if from == to => {
                    if let Some(v) = parse_answer(id, &buf[..n]) {
                        return Ok(v);
                    }
                }
                Ok(_) => continue,
                Err(e) if e.raw_os_error() == Some(10054) => continue,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                Err(_) => break,
            }
        }
    }
    Err("no answer from the VPN's name server".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn query_and_answer() {
        let q = super::build_query(0x1234, "dht.example.org").unwrap();
        // Answer: header + question + one compressed A record.
        let mut a = q.clone();
        a[2] = 0x81;
        a[3] = 0x80;
        a[7] = 1;
        a.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 192, 0, 2, 7]);
        let r = super::parse_answer(0x1234, &a).unwrap();
        assert_eq!(r, vec![std::net::Ipv4Addr::new(192, 0, 2, 7)]);
        assert!(super::parse_answer(0x9999, &a).is_none());
        assert!(super::parse_answer(0x1234, &a[..a.len() - 3]).is_none());
        assert!(super::build_query(1, "bad name").is_none());
    }

    /// Step 3, the attack test: broken answers by the thousand must never crash it.
    #[test]
    fn broken_answers() {
        let q = super::build_query(7, "a.b.example.org").unwrap();
        let mut good = q;
        good[2] = 0x81;
        good[7] = 3;
        for _ in 0..3 {
            good.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 1, 2, 3, 4]);
        }
        let rounds = std::env::var("HR_ROUNDS").ok().and_then(|x| x.parse().ok()).unwrap_or(50_000);
        let mut r = [0u8; 16];
        for _ in 0..rounds {
            crate::rand::fill(&mut r);
            let mut b = good.clone();
            for k in 0..1 + (r[0] % 4) as usize {
                let at = 2 + r[1 + k] as usize % (b.len() - 2);
                b[at] = [r[6 + k], 0xff, 0xc0, 0][(r[11] >> (2 * k)) as usize & 3];
            }
            b.truncate(if r[12] & 1 == 0 { b.len() } else { r[13] as usize % b.len() });
            if let Some(v) = super::parse_answer(7, &b) {
                assert!(v.len() <= 64);
            }
        }
    }
}
