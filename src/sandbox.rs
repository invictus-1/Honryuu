//! The box the worker runs in.
//!
//! - An AppContainer: its own identity with almost no rights. It can reach the
//!   internet (that's its job) but not the home network, and it can only open
//!   files that were handed to it: its own program and the download folder.
//!   Not your documents, passwords or other programs.
//! - A job: it can't start other programs, can't touch the desktop or the
//!   clipboard, has a memory limit, and dies with the supervisor.
//! - Windows' exploit protections, all switched on: no code made at run time,
//!   no foreign DLLs, no window system, no fonts, strict handle checks and more.
//!
//! No administrator rights are needed for any of this.

use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::{FromRawHandle, IntoRawHandle};
use std::path::Path;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_NONE_MAPPED, ERROR_SUCCESS, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSidToSidW, GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW, EXPLICIT_ACCESS_W,
    GRANT_ACCESS, REVOKE_ACCESS, SE_FILE_OBJECT, TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W, NO_MULTIPLE_TRUSTEE,
};
use windows_sys::Win32::Security::Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName};
use windows_sys::Win32::Security::{
    DeriveCapabilitySidsFromName, EqualSid, FreeSid, GetAce, LookupAccountSidW, OWNER_SECURITY_INFORMATION, GetSecurityDescriptorControl, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, INHERITED_ACE,
    PROTECTED_DACL_SECURITY_INFORMATION, SE_DACL_PROTECTED, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_DELETE_CHILD, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_UI_RESTRICTIONS,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_DESKTOP,
    JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS,
    JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
    JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess, InitializeProcThreadAttributeList, DETACHED_PROCESS,
    UpdateProcThreadAttribute, WaitForSingleObject, CREATE_SUSPENDED, EXTENDED_STARTUPINFO_PRESENT,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use crate::wide;

pub const CONTAINER_NAME: &str = "Honryuu.Engine";

// Exploit protections (winnt.h). First word:
const DEP: u64 = 0x01;
const SEHOP: u64 = 0x04;
const FORCE_RELOCATE: u64 = 1 << 8;
const HEAP_TERMINATE: u64 = 1 << 12;
const BOTTOM_UP_ASLR: u64 = 1 << 16;
const HIGH_ENTROPY_ASLR: u64 = 1 << 20;
const STRICT_HANDLES: u64 = 1 << 24;
const NO_WIN32K: u64 = 1 << 28;
const NO_EXTENSION_POINTS: u64 = 1 << 32;
const NO_DYNAMIC_CODE: u64 = 1 << 36;
const CFG: u64 = 1 << 40;
const ONLY_MICROSOFT_DLLS: u64 = 1 << 44;
const NO_FONTS: u64 = 1 << 48;
const NO_REMOTE_IMAGES: u64 = 1 << 52;
const NO_LOW_LABEL_IMAGES: u64 = 1 << 56;
const PREFER_SYSTEM32: u64 = 1 << 60;
// Second word:
const LOADER_INTEGRITY: u64 = 1 << 4;
const MODULE_TAMPERING: u64 = 1 << 12;
const RESTRICT_BRANCH_PREDICTION: u64 = 1 << 16;
const STORE_BYPASS_OFF: u64 = 1 << 24;

pub fn mitigations() -> [u64; 2] {
    [
        DEP | SEHOP
            | FORCE_RELOCATE
            | HEAP_TERMINATE
            | BOTTOM_UP_ASLR
            | HIGH_ENTROPY_ASLR
            | STRICT_HANDLES
            | NO_WIN32K
            | NO_EXTENSION_POINTS
            | NO_DYNAMIC_CODE
            | CFG
            | ONLY_MICROSOFT_DLLS
            | NO_FONTS
            | NO_REMOTE_IMAGES
            | NO_LOW_LABEL_IMAGES
            | PREFER_SYSTEM32,
        LOADER_INTEGRITY | MODULE_TAMPERING | RESTRICT_BRANCH_PREDICTION | STORE_BYPASS_OFF,
    ]
}

/// The box's identity. Created once per Windows user, then reused.
pub struct ContainerSid(PSID);

unsafe impl Send for ContainerSid {}

impl ContainerSid {
    pub fn get() -> Result<ContainerSid, String> {
        let name = wide(CONTAINER_NAME);
        let display = wide("Honryuu download part");
        let mut sid: PSID = std::ptr::null_mut();
        let hr = unsafe {
            CreateAppContainerProfile(name.as_ptr(), display.as_ptr(), display.as_ptr(), std::ptr::null(), 0, &mut sid)
        };
        if hr == 0 {
            return Ok(ContainerSid(sid));
        }
        // Already there from an earlier start.
        let hr2 = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
        if hr2 == 0 {
            Ok(ContainerSid(sid))
        } else {
            Err(format!("can't make the box (0x{:08x}, 0x{:08x})", hr as u32, hr2 as u32))
        }
    }

    /// The box's identity without making it: always the same for the same name.
    pub fn known() -> Result<ContainerSid, String> {
        let mut sid: PSID = std::ptr::null_mut();
        let hr = unsafe { DeriveAppContainerSidFromAppContainerName(wide(CONTAINER_NAME).as_ptr(), &mut sid) };
        if hr == 0 { Ok(ContainerSid(sid)) } else { Err(format!("can't name the box (0x{:08x})", hr as u32)) }
    }

    pub fn ptr(&self) -> PSID {
        self.0
    }
}

/// Takes the box itself out of Windows, for the uninstaller. Not there: also fine.
pub fn remove_box() -> bool {
    unsafe { DeleteAppContainerProfile(wide(CONTAINER_NAME).as_ptr()) == 0 }
}

impl Drop for ContainerSid {
    fn drop(&mut self) {
        unsafe { FreeSid(self.0) };
    }
}

/// The SID of a capability that Windows only knows by name. Freed with LocalFree.
fn named_capability(name: &str) -> Result<PSID, String> {
    let (mut groups, mut ngroups, mut sids, mut nsids): (*mut PSID, u32, *mut PSID, u32) = (std::ptr::null_mut(), 0, std::ptr::null_mut(), 0);
    unsafe {
        if DeriveCapabilitySidsFromName(wide(name).as_ptr(), &mut groups, &mut ngroups, &mut sids, &mut nsids) == 0 || nsids == 0 {
            return Err(format!("can't make capability {name}"));
        }
        for i in 0..ngroups as usize {
            LocalFree(*groups.add(i) as _);
        }
        let sid = *sids;
        for i in 1..nsids as usize {
            LocalFree(*sids.add(i) as _);
        }
        LocalFree(groups as _);
        LocalFree(sids as _);
        Ok(sid)
    }
}

pub enum Access {
    ReadExecute,
    Modify,
}

/// Lets the box use a folder (and everything in it).
pub fn grant(path: &Path, sid: &ContainerSid, access: Access) -> Result<(), String> {
    let rights = match access {
        Access::ReadExecute => FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
        Access::Modify => FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | DELETE | FILE_DELETE_CHILD,
    };
    change(path, sid, GRANT_ACCESS, rights)
}

/// Takes the box's rights back, also ones that something inside has of its own. Everybody else's stay.
///
/// From the inside out: the folder's own right goes last, so what was cut off can be seen and done again.
pub fn revoke(path: &Path, sid: &ContainerSid) -> Result<(), String> {
    let (mut open, mut failed) = (Vec::new(), None);
    if path.is_dir() {
        open.push(path.to_path_buf());
    }
    while let Some(d) = open.pop() {
        let inside = match std::fs::read_dir(&d) {
            Ok(i) => i,
            Err(e) => {
                failed = Some(format!("can't look into {} ({e})", d.display()));
                continue;
            }
        };
        for e in inside.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            // Never into a link: what's behind it isn't in this folder. And Windows takes "a." for "a",
            // so a name like that, which only a hostile program makes, could lead into one after all.
            if kind.is_symlink() || e.file_name().to_string_lossy().ends_with(['.', ' ']) {
                continue;
            }
            let f = e.path();
            if has_own(&f, sid).unwrap_or(false) {
                failed = change(&f, sid, REVOKE_ACCESS, 0).err().or(failed);
            }
            if kind.is_dir() {
                open.push(f);
            }
        }
    }
    if has_own(path, sid)? {
        change(path, sid, REVOKE_ACCESS, 0)?;
    }
    failed.map_or(Ok(()), Err)
}

/// Who may do what with this, as Windows keeps it. Freed with LocalFree.
fn permissions(path: &Path) -> Result<(*mut ACL, PSECURITY_DESCRIPTOR), String> {
    let p = wide(&path.to_string_lossy());
    let mut acl: *mut ACL = std::ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let none = std::ptr::null_mut();
    let r = unsafe { GetNamedSecurityInfoW(p.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, none, none, &mut acl, std::ptr::null_mut(), &mut sd) };
    if r == ERROR_SUCCESS { Ok((acl, sd)) } else { Err(format!("can't read permissions of {} ({r})", path.display())) }
}

/// Whether `path` belongs to a Windows account this PC doesn't know any more, as after Windows was
/// installed again. Then only its owner or an administrator may change who may use it.
pub fn owner_unknown(path: &Path) -> bool {
    let p = wide(&path.to_string_lossy());
    let (mut owner, mut sd): (PSID, PSECURITY_DESCRIPTOR) = (std::ptr::null_mut(), std::ptr::null_mut());
    let none = std::ptr::null_mut();
    unsafe {
        if GetNamedSecurityInfoW(p.as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, &mut owner, none, std::ptr::null_mut(), std::ptr::null_mut(), &mut sd) != ERROR_SUCCESS {
            return false;
        }
        let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
        let (mut n, mut d, mut kind) = (256u32, 256u32, 0);
        let known = owner.is_null() || LookupAccountSidW(std::ptr::null(), owner, name.as_mut_ptr(), &mut n, domain.as_mut_ptr(), &mut d, &mut kind) != 0;
        let unmapped = !known && GetLastError() == ERROR_NONE_MAPPED;
        LocalFree(sd as _);
        unmapped
    }
}

/// What to say then. Honryuu never takes a folder over by itself.
pub fn former_owner(path: &Path) -> String {
    format!(
        "Windows doesn't let Honryuu give its download part the right to use “{}”: it belongs to a Windows account this PC doesn't know any more, for example from before Windows was installed again. \
         Choose a new, empty folder. Or make it yours in Windows first: right-click it, Properties, Security, Advanced, and change its owner to you. Honryuu never does that by itself.",
        path.display()
    )
}

/// Whether the box was given a right on exactly this, not only through the folder it's in.
pub fn has_own(path: &Path, sid: &ContainerSid) -> Result<bool, String> {
    const ALLOWED: u8 = 0;
    let (acl, sd) = permissions(path)?;
    unsafe {
        let n = if acl.is_null() { 0 } else { (*acl).AceCount as u32 };
        let found = (0..n).any(|i| {
            let mut ace: *mut c_void = std::ptr::null_mut();
            if GetAce(acl, i, &mut ace) == 0 {
                return false;
            }
            let h = &*(ace as *const ACE_HEADER);
            h.AceType == ALLOWED && h.AceFlags as u32 & INHERITED_ACE == 0 && EqualSid(&raw mut (*(ace as *mut ACCESS_ALLOWED_ACE)).SidStart as PSID, sid.ptr()) != 0
        });
        LocalFree(sd as _);
        Ok(found)
    }
}

fn change(path: &Path, sid: &ContainerSid, mode: i32, rights: u32) -> Result<(), String> {
    let p = wide(&path.to_string_lossy());
    let (old, sd) = permissions(path)?;
    unsafe {
        // Without any list, everybody may do everything. A list with only the box in it would lock the user out.
        if old.is_null() {
            LocalFree(sd as _);
            return Ok(());
        }
        // Somebody may have cut this folder off from what's above it. It stays cut off.
        let (mut control, mut revision) = (0, 0);
        let cut = GetSecurityDescriptorControl(sd, &mut control, &mut revision) != 0 && control & SE_DACL_PROTECTED != 0;
        let ea = EXPLICIT_ACCESS_W {
            grfAccessPermissions: rights,
            grfAccessMode: mode,
            grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: std::ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                ptstrName: sid.ptr() as *mut u16,
            },
        };
        let mut new: *mut ACL = std::ptr::null_mut();
        let r = SetEntriesInAclW(1, &ea, old, &mut new);
        if r != ERROR_SUCCESS {
            LocalFree(sd as _);
            return Err(format!("can't build permissions ({r})"));
        }
        let r = SetNamedSecurityInfoW(
            p.as_ptr() as *mut u16,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | if cut { PROTECTED_DACL_SECURITY_INFORMATION } else { 0 },
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            new,
            std::ptr::null_mut(),
        );
        LocalFree(new as _);
        LocalFree(sd as _);
        if r == ERROR_ACCESS_DENIED && owner_unknown(path) {
            return Err(former_owner(path));
        }
        if r != ERROR_SUCCESS {
            return Err(format!("can't set permissions on {} ({r})", path.display()));
        }
    }
    Ok(())
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn pipe() -> Result<(HANDLE, HANDLE), String> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    let (mut r, mut w): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
    if unsafe { CreatePipe(&mut r, &mut w, &sa, 1 << 20) } == 0 {
        return Err(format!("can't make a pipe: {}", std::io::Error::last_os_error()));
    }
    Ok((r, w))
}

/// A running worker in its box.
pub struct Boxed {
    job: Handle,
    process: Handle,
    pub pid: u32,
    pub input: Option<File>,
    pub output: Option<File>,
}

impl Boxed {
    /// Ends the worker at once (and anything it might have started).
    pub fn kill(&mut self) {
        unsafe { TerminateJobObject(self.job.0, 1) };
        self.input = None;
    }

    /// Waits up to `ms` for the worker to end. Returns its exit code.
    pub fn wait(&self, ms: u32) -> Option<u32> {
        unsafe {
            if WaitForSingleObject(self.process.0, ms) == WAIT_OBJECT_0 {
                let mut code = 0u32;
                GetExitCodeProcess(self.process.0, &mut code);
                Some(code)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
impl Boxed {
    /// Nobody in the box, and already ended: for tests of what goes on around it.
    pub fn nobody() -> Boxed {
        let ended = unsafe { windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 1, 1, std::ptr::null()) };
        Boxed { job: Handle(std::ptr::null_mut()), process: Handle(ended), pid: u32::MAX, input: None, output: None }
    }
}

impl Drop for Boxed {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Starts `exe worker` inside the box. `stderr` receives the worker's own error output.
pub fn spawn(exe: &Path, workdir: &Path, sid: &ContainerSid, stderr: File, mitigation: [u64; 2]) -> Result<Boxed, String> {
    unsafe {
        // The job first, so the worker is inside it before it runs a single instruction.
        let job = Handle(CreateJobObjectW(std::ptr::null(), std::ptr::null()));
        if job.0.is_null() {
            return Err("can't make a job".into());
        }
        let mut lim: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        lim.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_JOB_MEMORY;
        lim.BasicLimitInformation.ActiveProcessLimit = 1;
        lim.JobMemoryLimit = 4 << 30;
        if SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            &lim as *const _ as *const c_void,
            std::mem::size_of_val(&lim) as u32,
        ) == 0
        {
            return Err(format!("can't limit the job: {}", std::io::Error::last_os_error()));
        }
        let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
                | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                | JOB_OBJECT_UILIMIT_EXITWINDOWS
                | JOB_OBJECT_UILIMIT_GLOBALATOMS
                | JOB_OBJECT_UILIMIT_HANDLES
                | JOB_OBJECT_UILIMIT_READCLIPBOARD
                | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        };
        SetInformationJobObject(job.0, JobObjectBasicUIRestrictions, &ui as *const _ as *const c_void, std::mem::size_of_val(&ui) as u32);

        // Pipes: the worker's input and output. Our ends aren't inherited.
        let (in_r, in_w) = pipe()?;
        let (out_r, out_w) = pipe()?;
        let (in_r, in_w, out_r, out_w) = (Handle(in_r), Handle(in_w), Handle(out_r), Handle(out_w));
        SetHandleInformation(in_w.0, HANDLE_FLAG_INHERIT, 0);
        SetHandleInformation(out_r.0, HANDLE_FLAG_INHERIT, 0);
        let err_h = Handle(stderr.into_raw_handle() as HANDLE);
        SetHandleInformation(err_h.0, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);

        // Internet only: "internetClient" and "internetClientServer" (so peers
        // can reach us on the forwarded port). Not "privateNetworkClientServer":
        // the home network stays out of reach.
        let mut caps_sids: Vec<PSID> = Vec::new();
        for s in ["S-1-15-3-1", "S-1-15-3-2"] {
            let mut p: PSID = std::ptr::null_mut();
            if ConvertStringSidToSidW(wide(s).as_ptr(), &mut p) == 0 {
                return Err("can't make capability".into());
            }
            caps_sids.push(p);
        }
        // In the strict box Windows' own network part can't even start without
        // reading its settings.
        caps_sids.push(named_capability("registryRead")?);
        let mut caps: Vec<SID_AND_ATTRIBUTES> =
            caps_sids.iter().map(|&p| SID_AND_ATTRIBUTES { Sid: p, Attributes: 4 /* SE_GROUP_ENABLED */ }).collect();
        let seccap = SECURITY_CAPABILITIES {
            AppContainerSid: sid.ptr(),
            Capabilities: caps.as_mut_ptr(),
            CapabilityCount: caps.len() as u32,
            Reserved: 0,
        };
        let child_policy: u32 = 1; // PROCESS_CREATION_CHILD_PROCESS_RESTRICTED
        // The stricter kind of AppContainer: what Windows opens to "all app
        // packages" stays closed for us too.
        let strict: u32 = 1;
        let inherit: [HANDLE; 3] = [in_r.0, out_w.0, err_h.0];

        let mut size: usize = 0;
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 5, 0, &mut size);
        let mut attr_buf = vec![0u8; size];
        let attrs = attr_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(attrs, 5, 0, &mut size) == 0 {
            return Err("can't prepare the box".into());
        }
        let ok = UpdateProcThreadAttribute(
            attrs,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            &seccap as *const _ as *const c_void,
            std::mem::size_of_val(&seccap),
            std::ptr::null_mut(),
            std::ptr::null(),
        ) != 0
            && UpdateProcThreadAttribute(
                attrs,
                0,
                PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY as usize,
                mitigation.as_ptr() as *const c_void,
                16,
                std::ptr::null_mut(),
                std::ptr::null(),
            ) != 0
            && UpdateProcThreadAttribute(
                attrs,
                0,
                PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY as usize,
                &child_policy as *const _ as *const c_void,
                4,
                std::ptr::null_mut(),
                std::ptr::null(),
            ) != 0
            && UpdateProcThreadAttribute(
                attrs,
                0,
                PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY as usize,
                &strict as *const _ as *const c_void,
                4,
                std::ptr::null_mut(),
                std::ptr::null(),
            ) != 0
            && UpdateProcThreadAttribute(
                attrs,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                inherit.as_ptr() as *const c_void,
                std::mem::size_of_val(&inherit),
                std::ptr::null_mut(),
                std::ptr::null(),
            ) != 0;
        if !ok {
            DeleteProcThreadAttributeList(attrs);
            return Err(format!("can't set up the box: {}", std::io::Error::last_os_error()));
        }

        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = in_r.0;
        si.StartupInfo.hStdOutput = out_w.0;
        si.StartupInfo.hStdError = err_h.0;
        si.lpAttributeList = attrs;

        let exe_w = wide(&exe.to_string_lossy());
        let mut cmd = wide(&format!("\"{}\" worker", exe.display()));
        let dir_w = wide(&workdir.to_string_lossy());
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let created = CreateProcessW(
            exe_w.as_ptr(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | DETACHED_PROCESS | CREATE_SUSPENDED,
            std::ptr::null(),
            dir_w.as_ptr(),
            &si.StartupInfo,
            &mut pi,
        );
        let create_err = std::io::Error::last_os_error();
        DeleteProcThreadAttributeList(attrs);
        for p in caps_sids {
            LocalFree(p as _);
        }
        if created == 0 {
            return Err(format!("can't start the worker in its box: {create_err}"));
        }
        let process = Handle(pi.hProcess);
        let thread = Handle(pi.hThread);
        if AssignProcessToJobObject(job.0, process.0) == 0 {
            let e = std::io::Error::last_os_error();
            windows_sys::Win32::System::Threading::TerminateProcess(process.0, 1);
            return Err(format!("can't put the worker in its job: {e}"));
        }
        ResumeThread(thread.0);
        drop(thread);

        // Our ends of the pipes.
        let input = File::from_raw_handle(in_w.0 as _);
        std::mem::forget(in_w);
        let output = File::from_raw_handle(out_r.0 as _);
        std::mem::forget(out_r);
        Ok(Boxed { job, process, pid: pi.dwProcessId, input: Some(input), output: Some(output) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_owners_are_known() {
        // Made by us, and one of Windows' own: both have owners this PC knows.
        let mine = std::env::temp_dir().join(format!("honryuu-owner-{}", std::process::id()));
        std::fs::create_dir_all(&mine).unwrap();
        assert!(!owner_unknown(&mine));
        assert!(!owner_unknown(Path::new("C:\\Windows")));
        // Not there: nothing to say about it.
        assert!(!owner_unknown(&mine.join("not there")));
        std::fs::remove_dir(&mine).unwrap();
        let words = former_owner(Path::new("D:\\Old"));
        assert!(words.contains("D:\\Old") && words.contains("never does that by itself"));
    }

    /// Only in Windows Sandbox: notes/setup-tools/round.sh makes a folder whose owner account was
    /// deleted afterwards, and names it in HONRYUU_GONE.
    #[test]
    #[ignore]
    fn a_folder_of_a_gone_account_is_explained() {
        let p = std::path::PathBuf::from(std::env::var_os("HONRYUU_GONE").expect("only in the sandbox"));
        assert!(owner_unknown(&p));
        let e = grant(&p, &ContainerSid::known().unwrap(), Access::Modify).unwrap_err();
        assert!(e.contains("never does that by itself"), "{e}");
    }
}
