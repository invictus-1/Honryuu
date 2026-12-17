//! The leak check: which address the outside world sees, beside the one the VPN says is its own.
//! Only on a click, and only through the VPN (`web.rs`), like everything Honryuu asks itself.
//!
//! The outside is asked by `icanhazip.com` (Chris, 2026-12-14): it answers with nothing but the
//! address. The VPN's own address comes from its gateway (NAT-PMP), where the VPN offers that.

use std::net::Ipv4Addr;

use honryuu::natpmp;
use honryuu::problem_list::Problem;
use honryuu::problems::{note, Detail};
use honryuu::view::Leaving;
use serde_json::{json, Value};
use tauri::{State, Url};

use crate::web::{get, the_way, Fail};
use crate::App;

const ASK: &str = "https://ipv4.icanhazip.com/";
const NO_VPN: &str = "The leak check only asks through your VPN, and it isn't connected right now. Connect it, then try again.";

fn only_icanhazip(u: &Url) -> bool {
    matches!(u.host_str(), Some("ipv4.icanhazip.com" | "icanhazip.com"))
}

/// The answer: one address and maybe a line break, nothing else.
fn read(body: &[u8]) -> Option<Ipv4Addr> {
    std::str::from_utf8(body).ok()?.trim().parse().ok()
}

#[tauri::command(async)]
pub fn leak_check(app: State<App>) -> Result<Value, String> {
    let w = the_way(&app, NO_VPN)?;
    let body = get(&w, ASK, "text/plain", 256, &only_icanhazip, &mut |_, _| ()).map_err(|f| {
        note(Problem::LeakCheck, match f {
            Fail::Status(code) => Detail::Http(code),
            _ => Detail::None,
        });
        "The check couldn't reach its server. Try again in a little while.".to_string()
    })?;
    let seen = read(&body).ok_or_else(|| {
        note(Problem::LeakCheck, Detail::None);
        "The check's server sent something unexpected. Try again later.".to_string()
    })?;
    // What the VPN itself says it is. Not every VPN tells.
    let vpn = w.gateway.filter(|_| !w.own && w.current()).and_then(|gw| {
        let sock = natpmp::vpn_udp_socket(w.local, w.if_index).ok()?;
        natpmp::public_address(&sock, gw, &Leaving::default()).ok()
    });
    Ok(json!({ "seen": seen.to_string(), "vpn": vpn.map(|v| v.to_string()), "same": vpn.map(|v| v == seen), "own": w.own }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_address_counts() {
        assert_eq!(read(b"203.0.113.7\n"), Some(Ipv4Addr::new(203, 0, 113, 7)));
        assert_eq!(read(b"<html>203.0.113.7</html>"), None);
        assert_eq!(read(b"2001:db8::1\n"), None);
        assert_eq!(read(&[0xff, 0xfe]), None);
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(only_icanhazip(&u(ASK)));
        assert!(!only_icanhazip(&u("https://icanhazip.com.evil.io/")));
        assert!(!only_icanhazip(&u("https://evil.io/icanhazip.com")));
    }
}
