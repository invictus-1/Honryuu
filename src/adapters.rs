//! Network adapters: listing them, telling VPNs apart, and finding the chosen
//! VPN again by several signs (not by one number that could change).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GetBestInterface, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
    GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{
    IpDadStatePreferred, AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
};

use crate::from_wide;

#[derive(Clone, Debug, Default)]
pub struct Adapter {
    /// "{xxxxxxxx-...}", the name libtorrent uses for the device.
    pub guid: String,
    pub friendly_name: String,
    pub description: String,
    pub if_type: u32,
    pub if_index: u32,
    pub ipv6_if_index: u32,
    pub up: bool,
    /// Ready (not tentative or deprecated) addresses.
    pub ipv4: Vec<Ipv4Addr>,
    /// Ready global IPv6 addresses (no link-local).
    pub ipv6: Vec<Ipv6Addr>,
    /// Every address, also ones that aren't ready or never leave the adapter:
    /// libtorrent listens on those too.
    pub all: Vec<IpAddr>,
    pub gateways: Vec<IpAddr>,
    pub dns: Vec<IpAddr>,
}

impl Adapter {
    pub fn is_vpn(&self) -> bool {
        // 53 = virtual (WireGuard, Wintun), 131 = tunnel.
        if self.if_type == 53 || self.if_type == 131 {
            return true;
        }
        let text = format!("{} {}", self.friendly_name, self.description).to_lowercase();
        ["vpn", "wireguard", "wintun", "tap-windows", "openvpn", "proton", "mullvad", "nord", "tunnel"]
            .iter()
            .any(|w| text.contains(w))
    }

    /// Its name server over IPv4, or its gateway. Without a VPN (`own`) a name server on this PC
    /// itself is skipped: a question tied to the adapter never gets there.
    pub fn name_server(&self, own: bool) -> Option<Ipv4Addr> {
        let v4 = |l: &[IpAddr]| l.iter().find_map(|i| match i {
            IpAddr::V4(x) if !(own && x.is_loopback()) => Some(*x),
            _ => None,
        });
        v4(&self.dns).or_else(|| v4(&self.gateways))
    }

    pub fn addresses(&self) -> Vec<IpAddr> {
        let mut v: Vec<IpAddr> = self.ipv4.iter().map(|a| IpAddr::V4(*a)).collect();
        v.extend(self.ipv6.iter().map(|a| IpAddr::V6(*a)));
        v
    }
}

unsafe fn sockaddr(sa: &SOCKET_ADDRESS) -> Option<IpAddr> {
    if sa.lpSockaddr.is_null() {
        return None;
    }
    match (*sa.lpSockaddr).sa_family {
        AF_INET => {
            let a = &*(sa.lpSockaddr as *const SOCKADDR_IN);
            Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(a.sin_addr.S_un.S_addr))))
        }
        AF_INET6 => {
            let a = &*(sa.lpSockaddr as *const SOCKADDR_IN6);
            Some(IpAddr::V6(Ipv6Addr::from(a.sin6_addr.u.Byte)))
        }
        _ => None,
    }
}

pub fn list() -> Vec<Adapter> {
    let mut size: u32 = 32 * 1024;
    let mut buf: Vec<u64> = Vec::new();
    let mut complete = false;
    for _ in 0..5 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let r = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC as u32,
                GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST,
                std::ptr::null(),
                buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                &mut size,
            )
        };
        if r == NO_ERROR {
            complete = true;
            break;
        }
        if r != ERROR_BUFFER_OVERFLOW {
            return Vec::new();
        }
    }
    // The last attempt may have run out of space too. No linked list is valid then.
    if !complete {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    unsafe {
        while !p.is_null() {
            let a = &*p;
            let guid = if a.AdapterName.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(a.AdapterName as *const i8).to_string_lossy().into_owned()
            };
            let mut ad = Adapter {
                guid,
                friendly_name: from_wide(a.FriendlyName),
                description: from_wide(a.Description),
                if_type: a.IfType,
                if_index: a.Anonymous1.Anonymous.IfIndex,
                ipv6_if_index: a.Ipv6IfIndex,
                up: a.OperStatus == IfOperStatusUp,
                ..Default::default()
            };
            let mut u = a.FirstUnicastAddress;
            while !u.is_null() {
                let ua = &*u;
                ad.all.extend(sockaddr(&ua.Address));
                if ua.DadState == IpDadStatePreferred {
                    match sockaddr(&ua.Address) {
                        Some(IpAddr::V4(v4)) => ad.ipv4.push(v4),
                        Some(IpAddr::V6(v6)) => {
                            // Skip link-local (fe80::/10): it never leaves the adapter.
                            if v6.segments()[0] & 0xffc0 != 0xfe80 {
                                ad.ipv6.push(v6)
                            }
                        }
                        None => {}
                    }
                }
                u = ua.Next;
            }
            let mut g = a.FirstGatewayAddress;
            while !g.is_null() {
                if let Some(ip) = sockaddr(&(*g).Address) {
                    ad.gateways.push(ip);
                }
                g = (*g).Next;
            }
            let mut d = a.FirstDnsServerAddress;
            while !d.is_null() {
                if let Some(ip) = sockaddr(&(*d).Address) {
                    ad.dns.push(ip);
                }
                d = (*d).Next;
            }
            out.push(ad);
            p = a.Next;
        }
    }
    out
}

/// What we remember about the chosen VPN.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fingerprint {
    pub guid: String,
    pub friendly_name: String,
    pub description: String,
    pub if_type: u32,
}

impl Fingerprint {
    pub fn of(a: &Adapter) -> Self {
        Fingerprint {
            guid: a.guid.clone(),
            friendly_name: a.friendly_name.clone(),
            description: a.description.clone(),
            if_type: a.if_type,
        }
    }

    /// A replacement needs a fresh choice, even if the description is unchanged.
    pub fn matches(&self, a: &Adapter) -> bool {
        !self.guid.is_empty() && a.guid.eq_ignore_ascii_case(&self.guid)
    }

    /// The same name, description and type, but another Windows ID: the VPN was reinstalled or
    /// replaced. It's never used by itself. The person chooses it again in the settings.
    pub fn looks_replaced_by(&self, a: &Adapter) -> bool {
        !self.matches(a) && !self.friendly_name.is_empty() && a.friendly_name == self.friendly_name
            && a.description == self.description && a.if_type == self.if_type
    }
}

/// The chosen VPN isn't there, but a look-alike of it is on.
pub fn replaced(fp: &Fingerprint, all: &[Adapter]) -> bool {
    !all.iter().any(|a| fp.matches(a)) && all.iter().any(|a| a.up && fp.looks_replaced_by(a))
}

/// The adapter Windows sends the internet's traffic through now: with a VPN that takes everything,
/// that's the VPN. Only for "Only download through a VPN" switched off. Asking sends nothing.
pub fn default_route() -> Option<Adapter> {
    let mut index = 0u32;
    // Any address out on the internet does: only Windows' own table is looked at.
    let far = u32::from_ne_bytes([1, 1, 1, 1]);
    if unsafe { GetBestInterface(far, &mut index) } != NO_ERROR {
        return None;
    }
    list().into_iter().find(|a| a.if_index == index && a.up && !a.ipv4.is_empty())
}

/// Finds the chosen VPN among the current adapters.
pub fn find(fp: &Fingerprint) -> Option<Adapter> {
    list().into_iter().find(|a| fp.matches(a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_server_on_this_pc_is_only_skipped_without_a_vpn() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let a = Adapter { dns: vec![ip("::1"), ip("127.0.0.1")], gateways: vec![ip("192.168.1.1")], ..Default::default() };
        assert_eq!(a.name_server(true), Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!(a.name_server(false), Some(Ipv4Addr::LOCALHOST));
        assert_eq!(Adapter::default().name_server(true), None);
    }

    #[test]
    fn same_name_is_not_permission_for_a_new_adapter() {
        let mut a = Adapter {
            guid: "River".into(), friendly_name: "VPN".into(), description: "Tunnel".into(),
            if_type: 53, ..Default::default()
        };
        let choice = Fingerprint::of(&a);
        a.guid = "RIVER".into();
        assert!(choice.matches(&a));
        a.guid = "Other".into();
        assert!(!choice.matches(&a));
        assert!(!Fingerprint::default().matches(&Adapter::default()));
    }

    #[test]
    fn a_reinstalled_vpn_is_noticed_but_not_used() {
        let old = Adapter {
            guid: "River".into(), friendly_name: "VPN".into(), description: "Tunnel".into(),
            if_type: 53, up: true, ..Default::default()
        };
        let choice = Fingerprint::of(&old);
        let new = Adapter { guid: "Other".into(), ..old.clone() };
        assert!(choice.looks_replaced_by(&new) && !choice.matches(&new));
        assert!(replaced(&choice, &[new.clone()]));
        // Two alike: still only noticed, never chosen.
        assert!(replaced(&choice, &[new.clone(), Adapter { guid: "Third".into(), ..new.clone() }]));
        // The chosen one is back: nothing to say.
        assert!(!replaced(&choice, &[old.clone(), new.clone()]));
        // Off, another description or another type: not a replacement.
        assert!(!replaced(&choice, &[Adapter { up: false, ..new.clone() }]));
        assert!(!replaced(&choice, &[Adapter { description: "Other tunnel".into(), ..new.clone() }]));
        assert!(!replaced(&choice, &[Adapter { if_type: 6, ..new.clone() }]));
        assert!(!replaced(&Fingerprint::default(), &[new]));
    }

    #[test]
    fn the_way_out_is_one_of_the_adapters() {
        // Only looks: whether this PC is online decides if there is one.
        if let Some(a) = default_route() {
            assert!(list().iter().any(|b| b.guid == a.guid) && a.up && !a.ipv4.is_empty());
        }
    }
}
