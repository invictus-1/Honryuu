//! The extra lock in Windows' firewall: the box with the download part may not use the network cable
//! or Wi-Fi, so only a VPN is left. It's a second lock: Honryuu keeps to the VPN without it too.
//!
//! Only rules of our own group are ever touched, and only blocking ones are made. Changing the firewall
//! needs an administrator, so a second start of this program does just that and ends. It takes no
//! names, paths or anything else from outside.

use honryuu::sandbox::ContainerSid;
use windows::core::{w, Interface, Result, BSTR, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HLOCAL, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::*;
use windows::Win32::Security::{Authorization::ConvertSidToStringSidW, PSID};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IDispatch, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

const GROUP: &str = "Honryuu box";
const WAYS: [(&str, &str); 2] = [("Wired", "Lan"), ("Wireless", "Wireless")];
const DIRECTIONS: [(&str, NET_FW_RULE_DIRECTION); 2] = [("Outbound", NET_FW_RULE_DIR_OUT), ("Inbound", NET_FW_RULE_DIR_IN)];
/// What the second start is told.
pub const ADD: &str = "--lock-add";
pub const REMOVE: &str = "--lock-remove";

fn name(way: &str, direction: &str) -> String {
    format!("Honryuu box: VPN only ({way}, {direction})")
}

fn box_id() -> Result<BSTR> {
    let failed = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
    let sid = ContainerSid::known().map_err(|_| failed())?;
    unsafe {
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(PSID(sid.ptr()), &mut text)?;
        let s = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(BSTR::from(s.map_err(|_| failed())?))
    }
}

fn rules() -> Result<INetFwRules> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
        policy.Rules()
    }
}

/// The names of our rules that are there, and whether each still does its work.
fn ours(rules: &INetFwRules) -> Result<Vec<(String, bool)>> {
    let id = box_id()?;
    let mut found = Vec::new();
    unsafe {
        let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
        let mut profiles_on = true;
        for profile in [NET_FW_PROFILE2_DOMAIN, NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC] {
            profiles_on &= policy.get_FirewallEnabled(profile)? == VARIANT_TRUE;
        }
        let all: IEnumVARIANT = rules._NewEnum()?.cast()?;
        loop {
            let mut v = [VARIANT::default()];
            let mut n = 0;
            let status = all.Next(&mut v, &mut n);
            status.ok()?;
            if n == 0 {
                break;
            }
            let Ok(rule) = IDispatch::try_from(&v[0]).and_then(|d| d.cast::<INetFwRule3>()) else { continue };
            let title = rule.Name()?.to_string();
            let Some(i) = WAYS.iter().flat_map(|(way, kind)| DIRECTIONS.iter().map(move |(d, direction)| (name(way, d), *kind, *direction)))
                .find(|(expected, _, _)| expected.eq_ignore_ascii_case(&title)) else { continue };
            let (_, kind, direction) = i;
            let belongs_to_box = rule.Grouping()? == GROUP && rule.LocalAppPackageId()? == id;
            // Windows removes by name. A collision leaves both rules untouched.
            if !belongs_to_box || found.iter().any(|(old, _): &(String, bool)| old.eq_ignore_ascii_case(&title)) {
                return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
            }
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
    Ok(found)
}

/// Any of our rules, working or not.
pub fn some() -> bool {
    rules().and_then(|r| ours(&r)).is_ok_and(|o| !o.is_empty())
}

/// All four, and working. Anybody may ask that.
pub fn is_on() -> bool {
    let Ok(o) = rules().and_then(|r| ours(&r)) else { return false };
    WAYS.iter().all(|(w, _)| DIRECTIONS.iter().all(|(d, _)| o.iter().any(|(n, works)| *works && *n == name(w, d))))
}

/// Only an administrator can.
pub fn remove() -> Result<()> {
    let rules = rules()?;
    // By name, one at a time: Windows knows no other way.
    for (n, _) in ours(&rules)? {
        unsafe { rules.Remove(&BSTR::from(n))? };
    }
    Ok(())
}

/// All of them or none.
pub fn add() -> Result<()> {
    remove()?;
    add_all().inspect_err(|_| drop(remove()))
}

fn add_all() -> Result<()> {
    let (rules, id) = (rules()?, box_id()?);
    for (way, kind) in WAYS {
        for (direction, d) in DIRECTIONS {
            unsafe {
                let r: INetFwRule3 = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
                r.SetName(&BSTR::from(name(way, direction)))?;
                r.SetGrouping(&BSTR::from(GROUP))?;
                r.SetDescription(&BSTR::from("Keeps Honryuu's download part off wired and Wi-Fi connections."))?;
                r.SetDirection(d)?;
                r.SetAction(NET_FW_ACTION_BLOCK)?;
                r.SetLocalAppPackageId(&id)?;
                r.SetInterfaceTypes(&BSTR::from(kind))?;
                r.SetProfiles(NET_FW_PROFILE2_ALL.0)?;
                r.SetEnabled(VARIANT_TRUE)?;
                rules.Add(&r)?;
            }
        }
    }
    Ok(())
}

/// Starts this program once more, as administrator. Windows asks the user. False if they said no or it failed.
pub fn ask(what: &str) -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    // While Windows asks, nobody can put another program in our place.
    let Ok(_held) = crate::steps::hold(&me) else { return false };
    let (me, what) = (HSTRING::from(me.as_os_str()), HSTRING::from(what));
    unsafe {
        let mut i = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: windows::core::PCWSTR(me.as_ptr()),
            lpParameters: windows::core::PCWSTR(what.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        if ShellExecuteExW(&mut i).is_err() || i.hProcess.is_invalid() {
            return false;
        }
        WaitForSingleObject(i.hProcess, INFINITE);
        let mut code = 1;
        let r = GetExitCodeProcess(i.hProcess, &mut code);
        let _ = CloseHandle(i.hProcess);
        r.is_ok() && code == 0
    }
}
