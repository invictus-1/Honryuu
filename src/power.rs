//! Noticing sleep and wake: Windows tells us, and we also check for ourselves
//! (time that passed while the computer was asleep).

use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::System::Power::{
    PowerRegisterSuspendResumeNotification, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
};

static SUSPENDS: AtomicU32 = AtomicU32::new(0);
static RESUMES: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn on_power(_ctx: *const core::ffi::c_void, kind: u32, _setting: *const core::ffi::c_void) -> u32 {
    match kind {
        PBT_APMSUSPEND => {
            SUSPENDS.fetch_add(1, Ordering::SeqCst);
        }
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
            RESUMES.fetch_add(1, Ordering::SeqCst);
        }
        _ => {}
    }
    0
}

/// Asks Windows to tell us about sleep and wake. No window needed.
pub fn register() -> bool {
    // Windows keeps using this for as long as the program runs.
    let params: &'static mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(on_power),
        Context: std::ptr::null_mut(),
    }));
    let mut handle: *mut core::ffi::c_void = std::ptr::null_mut();
    let r = unsafe {
        PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            params as *mut _ as *mut core::ffi::c_void,
            &mut handle,
        )
    };
    r == 0
}

pub fn counts() -> (u32, u32) {
    (SUSPENDS.load(Ordering::SeqCst), RESUMES.load(Ordering::SeqCst))
}

/// Milliseconds the computer has spent asleep since it started: the clock
/// that counts sleep minus the one that doesn't.
pub fn asleep_ms() -> u64 {
    let with_sleep = unsafe { GetTickCount64() };
    let mut without: u64 = 0;
    unsafe { QueryUnbiasedInterruptTime(&mut without) };
    with_sleep.saturating_sub(without / 10_000)
}
