//! https for the feeds, inside the box: a TCP connection that can only leave
//! through the VPN adapter, and TLS with the OpenSSL that is linked in for
//! libtorrent anyway. Certificates are always checked, against Windows' own
//! list of trusted roots, and the name in them must fit. There is no switch to
//! turn that off. Only test programs can give another trusted certificate,
//! and only to their own calls (`Trust::Only`).

use std::ffi::{c_char, c_int, c_long, c_void, CString};
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::os::windows::io::{AsRawSocket, FromRawSocket};
use std::sync::OnceLock;
use std::time::Duration;

use windows_sys::Win32::Networking::WinSock::{
    bind, connect as ws_connect, getsockopt, ioctlsocket, setsockopt, socket, WSAGetLastError, WSAPoll, WSAStartup, AF_INET, FIONBIO, INVALID_SOCKET, IN_ADDR, IN_ADDR_0, IPPROTO_IP, IPPROTO_TCP,
    IP_UNICAST_IF, POLLWRNORM, SOCKADDR, SOCKADDR_IN, SOCKET, SOCK_STREAM, SOL_SOCKET, SO_ERROR, WSADATA, WSAEWOULDBLOCK, WSAPOLLFD,
};
use windows_sys::Win32::Security::Cryptography::{CertCloseStore, CertEnumCertificatesInStore, CertOpenSystemStoreW};

#[allow(non_snake_case)]
extern "C" {
    fn TLS_client_method() -> *const c_void;
    fn TLS_server_method() -> *const c_void;
    fn SSL_CTX_new(m: *const c_void) -> *mut c_void;
    fn SSL_CTX_free(c: *mut c_void);
    fn SSL_CTX_ctrl(c: *mut c_void, cmd: c_int, larg: c_long, parg: *mut c_void) -> c_long;
    fn SSL_CTX_set_options(c: *mut c_void, op: u64) -> u64;
    fn SSL_CTX_set_verify(c: *mut c_void, mode: c_int, cb: *const c_void);
    fn SSL_CTX_get_cert_store(c: *mut c_void) -> *mut c_void;
    fn SSL_CTX_use_certificate(c: *mut c_void, x: *mut c_void) -> c_int;
    fn SSL_CTX_use_PrivateKey(c: *mut c_void, k: *mut c_void) -> c_int;
    fn X509_STORE_add_cert(store: *mut c_void, x: *mut c_void) -> c_int;
    fn d2i_X509(a: *mut *mut c_void, pp: *mut *const u8, len: c_long) -> *mut c_void;
    fn i2d_X509(x: *mut c_void, out: *mut *mut u8) -> c_int;
    fn X509_free(x: *mut c_void);
    fn SSL_new(c: *mut c_void) -> *mut c_void;
    fn SSL_free(s: *mut c_void);
    fn SSL_set_fd(s: *mut c_void, fd: c_int) -> c_int;
    fn SSL_ctrl(s: *mut c_void, cmd: c_int, larg: c_long, parg: *mut c_void) -> c_long;
    fn SSL_set1_host(s: *mut c_void, host: *const c_char) -> c_int;
    fn SSL_get0_param(s: *mut c_void) -> *mut c_void;
    fn X509_VERIFY_PARAM_set1_ip_asc(p: *mut c_void, ip: *const c_char) -> c_int;
    fn SSL_connect(s: *mut c_void) -> c_int;
    fn SSL_accept(s: *mut c_void) -> c_int;
    fn SSL_read(s: *mut c_void, buf: *mut c_void, num: c_int) -> c_int;
    fn SSL_write(s: *mut c_void, buf: *const c_void, num: c_int) -> c_int;
    fn SSL_get_error(s: *mut c_void, ret: c_int) -> c_int;
    fn SSL_get_verify_result(s: *mut c_void) -> c_long;
    fn SSL_get1_peer_certificate(s: *mut c_void) -> *mut c_void;
    fn ERR_clear_error();
    // Only for the test's own certificate.
    fn EVP_PKEY_Q_keygen(libctx: *mut c_void, propq: *const c_char, kind: *const c_char, ...) -> *mut c_void;
    fn EVP_PKEY_free(k: *mut c_void);
    fn X509_new() -> *mut c_void;
    fn X509_set_version(x: *mut c_void, v: c_long) -> c_int;
    fn X509_get_serialNumber(x: *mut c_void) -> *mut c_void;
    fn ASN1_INTEGER_set(a: *mut c_void, v: c_long) -> c_int;
    fn X509_getm_notBefore(x: *mut c_void) -> *mut c_void;
    fn X509_getm_notAfter(x: *mut c_void) -> *mut c_void;
    fn X509_gmtime_adj(t: *mut c_void, adj: c_long) -> *mut c_void;
    fn X509_set_pubkey(x: *mut c_void, k: *mut c_void) -> c_int;
    fn X509_get_subject_name(x: *mut c_void) -> *mut c_void;
    fn X509_NAME_add_entry_by_txt(n: *mut c_void, field: *const c_char, kind: c_int, bytes: *const u8, len: c_int, loc: c_int, set: c_int) -> c_int;
    fn X509_set_issuer_name(x: *mut c_void, n: *mut c_void) -> c_int;
    fn X509V3_EXT_conf_nid(conf: *mut c_void, ctx: *mut c_void, nid: c_int, value: *const c_char) -> *mut c_void;
    fn X509_add_ext(x: *mut c_void, e: *mut c_void, loc: c_int) -> c_int;
    fn X509_EXTENSION_free(e: *mut c_void);
    fn X509_sign(x: *mut c_void, k: *mut c_void, md: *const c_void) -> c_int;
    fn EVP_sha256() -> *const c_void;
}

const SSL_VERIFY_PEER: c_int = 1;
const SSL_CTRL_SET_TLSEXT_HOSTNAME: c_int = 55;
const SSL_CTRL_SET_MIN_PROTO_VERSION: c_int = 123;
const TLS1_2_VERSION: c_long = 0x0303;
const SSL_OP_IGNORE_UNEXPECTED_EOF: u64 = 1 << 7;
const SSL_ERROR_WANT_READ: c_int = 2;
const SSL_ERROR_WANT_WRITE: c_int = 3;
const SSL_ERROR_ZERO_RETURN: c_int = 6;
const NID_SUBJECT_ALT_NAME: c_int = 85;
const MBSTRING_ASC: c_int = 0x1001;

/// Whom to believe.
pub enum Trust {
    /// Windows' own trusted roots. The only choice outside tests.
    Windows,
    /// Only this certificate (DER). Test programs only.
    Only(Vec<u8>),
}

struct Ctx(*mut c_void);
// OpenSSL's contexts may be shared between threads once they're set up.
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}

fn add_der(store: *mut c_void, der: &[u8]) -> bool {
    let mut p = der.as_ptr();
    let x = unsafe { d2i_X509(std::ptr::null_mut(), &mut p, der.len() as c_long) };
    if x.is_null() {
        return false;
    }
    let ok = unsafe { X509_STORE_add_cert(store, x) } == 1;
    unsafe { X509_free(x) };
    ok
}

fn new_client(trust: &Trust) -> Option<Ctx> {
    unsafe {
        let c = SSL_CTX_new(TLS_client_method());
        if c.is_null() {
            return None;
        }
        SSL_CTX_ctrl(c, SSL_CTRL_SET_MIN_PROTO_VERSION, TLS1_2_VERSION, std::ptr::null_mut());
        SSL_CTX_set_options(c, SSL_OP_IGNORE_UNEXPECTED_EOF);
        SSL_CTX_set_verify(c, SSL_VERIFY_PEER, std::ptr::null());
        let store = SSL_CTX_get_cert_store(c);
        let mut n = 0;
        match trust {
            Trust::Only(der) => n += add_der(store, der) as u32,
            Trust::Windows => {
                let root = crate::wide("ROOT");
                let sys = CertOpenSystemStoreW(0, root.as_ptr());
                if !sys.is_null() {
                    let mut cert = CertEnumCertificatesInStore(sys, std::ptr::null());
                    while !cert.is_null() {
                        let der = std::slice::from_raw_parts((*cert).pbCertEncoded, (*cert).cbCertEncoded as usize);
                        n += add_der(store, der) as u32;
                        cert = CertEnumCertificatesInStore(sys, cert);
                    }
                    CertCloseStore(sys, 0);
                }
            }
        }
        ERR_clear_error();
        if n == 0 {
            // Nobody to believe: nothing would ever work, so say so plainly.
            SSL_CTX_free(c);
            return None;
        }
        Some(Ctx(c))
    }
}

/// How many of Windows' roots the box could read. 0 = https can't work.
pub fn roots_ok() -> bool {
    windows_ctx().is_some()
}

fn windows_ctx() -> Option<&'static Ctx> {
    static C: OnceLock<Option<Ctx>> = OnceLock::new();
    C.get_or_init(|| new_client(&Trust::Windows)).as_ref()
}

fn wsa() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| unsafe {
        let mut d: WSADATA = std::mem::zeroed();
        WSAStartup(0x0202, &mut d);
    });
}

fn sockaddr(a: SocketAddrV4) -> SOCKADDR_IN {
    SOCKADDR_IN { sin_family: AF_INET, sin_port: a.port().to_be(), sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes(a.ip().octets()) } }, sin_zero: [0; 8] }
}

/// A TCP connection that can only leave through one adapter: bound to our
/// address on it, and pinned to it, like the name lookups (natpmp.rs).
/// `via` None: tests on this PC only.
pub fn connect(to: SocketAddrV4, via: Option<(Ipv4Addr, u32)>, timeout: Duration) -> io::Result<TcpStream> {
    wsa();
    unsafe {
        let s: SOCKET = socket(AF_INET as i32, SOCK_STREAM, IPPROTO_TCP);
        if s == INVALID_SOCKET {
            return Err(io::Error::from_raw_os_error(WSAGetLastError()));
        }
        // From here on std closes it.
        let stream = TcpStream::from_raw_socket(s as u64);
        let fail = || Err(io::Error::from_raw_os_error(WSAGetLastError()));
        if let Some((local, if_index)) = via {
            let me = sockaddr(SocketAddrV4::new(local, 0));
            if bind(s, &me as *const SOCKADDR_IN as *const SOCKADDR, std::mem::size_of::<SOCKADDR_IN>() as i32) != 0 {
                return fail();
            }
            let idx: u32 = if_index.to_be();
            if setsockopt(s, IPPROTO_IP, IP_UNICAST_IF, &idx as *const u32 as *const u8, 4) != 0 {
                return fail();
            }
        }
        let mut on: u32 = 1;
        if ioctlsocket(s, FIONBIO, &mut on) != 0 {
            return fail();
        }
        let there = sockaddr(to);
        if ws_connect(s, &there as *const SOCKADDR_IN as *const SOCKADDR, std::mem::size_of::<SOCKADDR_IN>() as i32) != 0 && WSAGetLastError() != WSAEWOULDBLOCK {
            return fail();
        }
        let mut p = WSAPOLLFD { fd: s, events: POLLWRNORM, revents: 0 };
        let n = WSAPoll(&mut p, 1, timeout.as_millis().min(i32::MAX as u128) as i32);
        if n == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut err: i32 = 0;
        let mut len = 4;
        if n < 0 || getsockopt(s, SOL_SOCKET, SO_ERROR, &mut err as *mut i32 as *mut u8, &mut len) != 0 {
            return fail();
        }
        if err != 0 {
            return Err(io::Error::from_raw_os_error(err));
        }
        let mut off: u32 = 0;
        if ioctlsocket(s, FIONBIO, &mut off) != 0 {
            return fail();
        }
        Ok(stream)
    }
}

/// One TLS connection. Reading and writing block, with the socket's timeouts;
/// whoever needs a hard end shuts the socket from elsewhere.
pub struct Tls {
    ssl: *mut c_void,
    sock: TcpStream,
}

unsafe impl Send for Tls {}

impl Drop for Tls {
    fn drop(&mut self) {
        unsafe { SSL_free(self.ssl) }
    }
}

fn new_ssl(ctx: *mut c_void, sock: &TcpStream) -> Option<*mut c_void> {
    unsafe {
        let ssl = SSL_new(ctx);
        if ssl.is_null() {
            return None;
        }
        // Socket numbers fit: OpenSSL itself casts them on Windows.
        if SSL_set_fd(ssl, sock.as_raw_socket() as c_int) != 1 {
            SSL_free(ssl);
            return None;
        }
        Some(ssl)
    }
}

impl Tls {
    /// Connects and checks the certificate for `host` (a name or an IPv4 address).
    pub fn client(sock: TcpStream, host: &str, trust: &Trust) -> Result<Tls, &'static str> {
        let h = CString::new(host).map_err(|_| "tls")?;
        let own = match trust {
            Trust::Windows => None,
            Trust::Only(_) => Some(new_client(trust).ok_or("tls")?),
        };
        let ctx = match &own {
            Some(c) => c.0,
            None => windows_ctx().ok_or("tls")?.0,
        };
        unsafe {
            ERR_clear_error();
            let ssl = new_ssl(ctx, &sock);
            // A context of its own goes with the connection: SSL_new holds it.
            if let Some(c) = own {
                SSL_CTX_free(c.0);
            }
            let t = Tls { ssl: ssl.ok_or("tls")?, sock };
            let ip = host.parse::<Ipv4Addr>().is_ok();
            let named = if ip {
                X509_VERIFY_PARAM_set1_ip_asc(SSL_get0_param(t.ssl), h.as_ptr()) == 1
            } else {
                SSL_ctrl(t.ssl, SSL_CTRL_SET_TLSEXT_HOSTNAME, 0, h.as_ptr() as *mut c_void) == 1 && SSL_set1_host(t.ssl, h.as_ptr()) == 1
            };
            if !named {
                return Err("tls");
            }
            if SSL_connect(t.ssl) != 1 {
                ERR_clear_error();
                // A socket that was shut meanwhile ran out of time.
                return Err("tls");
            }
            let peer = SSL_get1_peer_certificate(t.ssl);
            let good = !peer.is_null() && SSL_get_verify_result(t.ssl) == 0;
            if !peer.is_null() {
                X509_free(peer);
            }
            if !good {
                return Err("tls");
            }
            Ok(t)
        }
    }

    /// The test's own side of a connection.
    pub fn server(sock: TcpStream, id: &TestId) -> Result<Tls, &'static str> {
        unsafe {
            ERR_clear_error();
            let ssl = new_ssl(id.ctx, &sock).ok_or("tls")?;
            let t = Tls { ssl, sock };
            if SSL_accept(t.ssl) != 1 {
                ERR_clear_error();
                return Err("tls");
            }
            Ok(t)
        }
    }

    pub fn socket(&self) -> &TcpStream {
        &self.sock
    }

    /// 0 = the other side has ended.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let want = buf.len().min(1 << 20) as c_int;
        unsafe {
            ERR_clear_error();
            let n = SSL_read(self.ssl, buf.as_mut_ptr() as *mut c_void, want);
            if n > 0 {
                return Ok(n as usize);
            }
            let e = SSL_get_error(self.ssl, n);
            ERR_clear_error();
            match e {
                SSL_ERROR_ZERO_RETURN => Ok(0),
                SSL_ERROR_WANT_READ | SSL_ERROR_WANT_WRITE => Err(io::ErrorKind::TimedOut.into()),
                _ => Err(io::Error::other("tls")),
            }
        }
    }

    pub fn write_all(&mut self, mut buf: &[u8]) -> io::Result<()> {
        while !buf.is_empty() {
            let n = unsafe {
                ERR_clear_error();
                SSL_write(self.ssl, buf.as_ptr() as *const c_void, buf.len().min(1 << 20) as c_int)
            };
            if n <= 0 {
                unsafe { ERR_clear_error() };
                return Err(io::Error::other("tls"));
            }
            buf = &buf[n as usize..];
        }
        Ok(())
    }
}

/// A made-up certificate for one address, and a server context with it. Only
/// for the attack test on this PC: whoever wants to believe it must be handed
/// `der` (`Trust::Only`).
pub struct TestId {
    ctx: *mut c_void,
    pub der: Vec<u8>,
}

unsafe impl Send for TestId {}
unsafe impl Sync for TestId {}

impl Drop for TestId {
    fn drop(&mut self) {
        unsafe { SSL_CTX_free(self.ctx) }
    }
}

pub fn test_id(ip: Ipv4Addr) -> Result<TestId, String> {
    unsafe {
        let key = EVP_PKEY_Q_keygen(std::ptr::null_mut(), std::ptr::null(), c"EC".as_ptr(), c"P-256".as_ptr());
        if key.is_null() {
            return Err("no key".into());
        }
        let x = X509_new();
        let san = CString::new(format!("IP:{ip}")).map_err(|e| e.to_string())?;
        let name = X509_get_subject_name(x);
        let ok = X509_set_version(x, 2) == 1
            && ASN1_INTEGER_set(X509_get_serialNumber(x), crate::rand::u16() as c_long + 1) == 1
            && !X509_gmtime_adj(X509_getm_notBefore(x), -3600).is_null()
            && !X509_gmtime_adj(X509_getm_notAfter(x), 2 * 86400).is_null()
            && X509_set_pubkey(x, key) == 1
            && X509_NAME_add_entry_by_txt(name, c"CN".as_ptr(), MBSTRING_ASC, b"Honryuu test feeds".as_ptr(), -1, -1, 0) == 1
            && X509_set_issuer_name(x, name) == 1;
        let ext = X509V3_EXT_conf_nid(std::ptr::null_mut(), std::ptr::null_mut(), NID_SUBJECT_ALT_NAME, san.as_ptr());
        let ok = ok && !ext.is_null() && X509_add_ext(x, ext, -1) == 1 && X509_sign(x, key, EVP_sha256()) > 0;
        if !ext.is_null() {
            X509_EXTENSION_free(ext);
        }
        let len = i2d_X509(x, std::ptr::null_mut());
        let mut der = vec![0u8; len.max(0) as usize];
        let mut p = der.as_mut_ptr();
        let ok = ok && len > 0 && i2d_X509(x, &mut p) == len;
        let ctx = SSL_CTX_new(TLS_server_method());
        let ok = ok && !ctx.is_null() && SSL_CTX_use_certificate(ctx, x) == 1 && SSL_CTX_use_PrivateKey(ctx, key) == 1;
        X509_free(x);
        EVP_PKEY_free(key);
        ERR_clear_error();
        if !ok {
            if !ctx.is_null() {
                SSL_CTX_free(ctx);
            }
            return Err("couldn't make a test certificate".into());
        }
        Ok(TestId { ctx, der })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn windows_roots_are_read() {
        assert!(roots_ok());
    }

    #[test]
    fn talks_tls_and_checks_the_certificate() {
        let ip = Ipv4Addr::LOCALHOST;
        let id = std::sync::Arc::new(test_id(ip).unwrap());
        let other = test_id(ip).unwrap();
        let l = std::net::TcpListener::bind((ip, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let srv = id.clone();
        let t = std::thread::spawn(move || {
            for _ in 0..4 {
                let (s, _) = l.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                if let Ok(mut c) = Tls::server(s, &srv) {
                    let mut b = [0u8; 4];
                    if c.read(&mut b).is_ok() {
                        let _ = c.write_all(b"pong");
                    }
                }
            }
        });
        let to = SocketAddrV4::new(ip, port);
        let go = |trust: &Trust, host: &str| -> Result<Vec<u8>, &'static str> {
            let s = connect(to, None, Duration::from_secs(5)).map_err(|_| "connect")?;
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut c = Tls::client(s, host, trust)?;
            c.write_all(b"ping").map_err(|_| "w")?;
            let mut b = [0u8; 4];
            let n = c.read(&mut b).map_err(|_| "r")?;
            Ok(b[..n].to_vec())
        };
        assert_eq!(go(&Trust::Only(id.der.clone()), "127.0.0.1").unwrap(), b"pong");
        // Another certificate, another address, or Windows' roots: refused.
        assert_eq!(go(&Trust::Only(other.der.clone()), "127.0.0.1"), Err("tls"));
        assert_eq!(go(&Trust::Only(id.der.clone()), "127.0.0.2"), Err("tls"));
        assert_eq!(go(&Trust::Windows, "127.0.0.1"), Err("tls"));
        t.join().unwrap();
        // Plain text is no TLS.
        let l = std::net::TcpListener::bind((ip, 0)).unwrap();
        let to = SocketAddrV4::new(ip, l.local_addr().unwrap().port());
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\nhello");
        });
        let s = connect(to, None, Duration::from_secs(5)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert!(Tls::client(s, "127.0.0.1", &Trust::Only(id.der.clone())).is_err());
        t.join().unwrap();
        // Nobody there.
        assert!(connect(to, None, Duration::from_secs(2)).is_err());
    }
}
