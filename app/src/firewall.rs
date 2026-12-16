//! Looks whether the extra lock in Windows' firewall is still there: the four blocking rules the setup
//! can add (installer/src/firewall.rs), so the box with the download part can't use the network cable
//! or Wi-Fi. Only looks. Honryuu never changes the firewall itself; the setup puts the lock back.
//!
//! Once it has been seen whole, a small file remembers that, so a lock that goes missing later is
//! said, and one that was never added isn't.

use std::path::Path;

use honryuu::sandbox::ContainerSid;
use windows::core::{Interface, BSTR, PWSTR};
use windows::Win32::Foundation::{LocalFree, HLOCAL, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::*;
use windows::Win32::Security::{Authorization::ConvertSidToStringSidW, PSID};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IDispatch, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Variant::VARIANT;

/// The setup's names for them.
const GROUP: &str = "Honryuu box";
const NAMES: [&str; 4] = [
    "Honryuu box: VPN only (Wired, Outbound)",
    "Honryuu box: VPN only (Wired, Inbound)",
    "Honryuu box: VPN only (Wireless, Outbound)",
    "Honryuu box: VPN only (Wireless, Inbound)",
];
/// Beside the settings: it was seen whole once.
const SEEN: &str = "firewall lock.txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    /// Never added, as far as Honryuu knows.
    None,
    /// All four rules, each on and blocking, for the box.
    On,
    /// It was there, and now none of its rules is.
    Missing,
    /// Some rules are missing, switched off or no longer blocking the box.
    Changed,
    /// Windows didn't say.
    Unreadable,
}

impl Lock {
    pub fn word(self) -> &'static str {
        match self {
            Lock::None => "none",
            Lock::On => "on",
            Lock::Missing => "missing",
            Lock::Changed => "changed",
            Lock::Unreadable => "unreadable",
        }
    }
}

fn box_id() -> windows::core::Result<String> {
    let failed = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
    let sid = ContainerSid::known().map_err(|_| failed())?;
    unsafe {
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(PSID(sid.ptr()), &mut text)?;
        let s = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        s.map_err(|_| failed())
    }
}

/// Our rules as Windows has them now: their names, and whether each still does its work.
fn rules() -> windows::core::Result<Vec<(String, bool)>> {
    let id = BSTR::from(box_id()?);
    let mut found = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
        let mut profiles_on = true;
        for profile in [NET_FW_PROFILE2_DOMAIN, NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC] {
            profiles_on &= policy.get_FirewallEnabled(profile)? == VARIANT_TRUE;
        }
        let all: IEnumVARIANT = policy.Rules()?._NewEnum()?.cast()?;
        loop {
            let mut v = [VARIANT::default()];
            let mut n = 0;
            let status = all.Next(&mut v, &mut n);
            status.ok()?;
            if n == 0 {
                break;
            }
            let Ok(rule) = IDispatch::try_from(&v[0]).and_then(|d| d.cast::<INetFwRule3>()) else { continue };
            if rule.Grouping().is_ok_and(|g| g == GROUP) {
                let title = rule.Name()?.to_string();
                let Some(i) = NAMES.iter().position(|n| *n == title) else { continue };
                let kind = if i < 2 { "Lan" } else { "Wireless" };
                let direction = if i % 2 == 0 { NET_FW_RULE_DIR_OUT } else { NET_FW_RULE_DIR_IN };
                let belongs_to_box = rule.LocalAppPackageId()? == id;
                let works = profiles_on && belongs_to_box && rule.Enabled()? == VARIANT_TRUE
                    && rule.Action()? == NET_FW_ACTION_BLOCK && rule.Direction()? == direction
                    && rule.InterfaceTypes()?.to_string().eq_ignore_ascii_case(kind)
                    && rule.Profiles()? & 7 == 7 && rule.Protocol()? == NET_FW_IP_PROTOCOL_ANY.0
                    && rule.LocalAddresses()? == "*" && rule.RemoteAddresses()? == "*"
                    && rule.ApplicationName()?.is_empty() && rule.ServiceName()?.is_empty()
                    && rule.Interfaces()?.Anonymous.Anonymous.vt == windows::Win32::System::Variant::VT_EMPTY;
                found.push((title, works));
            }
        }
    }
    Ok(found)
}

/// What the rules say, with what was seen before.
pub fn judge(found: Option<&[(String, bool)]>, seen_before: bool) -> Lock {
    let Some(found) = found else { return Lock::Unreadable };
    let whole = found.len() == NAMES.len() && NAMES.iter().all(|n| found.iter().any(|(m, works)| *works && m == n));
    match (whole, found.is_empty(), seen_before) {
        (true, _, _) => Lock::On,
        (false, true, true) => Lock::Missing,
        (false, true, false) => Lock::None,
        // Some of it is there, but not all of it working: somebody changed it.
        (false, false, _) => Lock::Changed,
    }
}

/// Looks now, and remembers a whole lock. Takes a moment: run it away from the window.
pub fn look(home: &Path) -> Lock {
    let seen = home.join(SEEN);
    let found = rules().ok();
    let lock = judge(found.as_deref(), seen.exists());
    if lock == Lock::On && !seen.exists() {
        let _ = std::fs::write(&seen, "The extra firewall lock was seen whole.\n");
    }
    lock
}

/// "I took it away myself": nothing to say about it any more.
pub fn forget(home: &Path) {
    let _ = std::fs::remove_file(home.join(SEEN));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_changed_and_never_there_are_told_apart() {
        let all: Vec<(String, bool)> = NAMES.iter().map(|n| (n.to_string(), true)).collect();
        assert_eq!(judge(Some(&all), false), Lock::On);
        assert_eq!(judge(Some(&[]), true), Lock::Missing);
        assert_eq!(judge(Some(&[]), false), Lock::None);
        assert_eq!(judge(Some(&all[..3]), true), Lock::Changed);
        let mut duplicate = all.clone();
        duplicate.push(all[0].clone());
        assert_eq!(judge(Some(&duplicate), true), Lock::Changed);
        let mut off = all.clone();
        off[2].1 = false;
        assert_eq!(judge(Some(&off), false), Lock::Changed);
        assert_eq!(judge(None, true), Lock::Unreadable);
        // A rule of another name in the group doesn't stand in for one of ours.
        let mut other = all.clone();
        other[0].0 = "Honryuu box: something else".into();
        assert_eq!(judge(Some(&other), true), Lock::Changed);
    }

    /// Only on a test machine (the sandbox): says what Settings would say about the lock now, for the
    /// home in HONRYUU_FW_HOME (so "seen whole before" is kept between runs).
    #[test]
    #[ignore]
    fn says_what_windows_has_now() {
        let Ok(home) = std::env::var("HONRYUU_FW_HOME") else { return };
        std::fs::create_dir_all(&home).unwrap();
        println!("LOCK {}", look(Path::new(&home)).word());
    }

    #[test]
    fn looking_changes_nothing() {
        // Whatever this PC has: looking twice gives the same, and never an error.
        let home = std::env::temp_dir().join(format!("honryuu-fw-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let first = look(&home);
        assert_eq!(look(&home), first);
        let _ = std::fs::remove_dir_all(&home);
    }
}
