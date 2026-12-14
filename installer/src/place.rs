//! Where everything goes. One value holds all of it, so a test can never reach the real Honryuu:
//! a test build knows no other place than the made-up one it's given.

use std::path::{Path, PathBuf};

use honryuu::{opens::Entries, startup::Entry};

pub const APP: &str = "Honryuu";
pub const EXE: &str = "Honryuu.exe";
pub const ENGINE: &str = "honryuu-engine.exe";
pub const UNINSTALLER: &str = "Uninstall Honryuu.exe";

pub struct Place {
    /// The program itself.
    pub program: PathBuf,
    /// List, statistics and settings.
    pub home: PathBuf,
    /// Where the window was last.
    pub window: PathBuf,
    pub start_menu: PathBuf,
    pub desktop: Option<PathBuf>,
    /// Under HKEY_CURRENT_USER.
    pub uninstall_key: String,
    classes: String,
    windows: String,
    /// False in tests: the box and the firewall belong to the real one.
    pub real: bool,
}

impl Place {
    #[cfg(not(feature = "testing"))]
    pub fn get() -> Option<Place> {
        let local = folder("LOCALAPPDATA")?;
        let roaming = folder("APPDATA")?;
        Some(Place {
            program: local.join("Programs").join(APP),
            home: local.join(APP),
            window: roaming.join("dev.seikatsu.honryuu"),
            start_menu: roaming.join(r"Microsoft\Windows\Start Menu\Programs\Honryuu.lnk"),
            desktop: desktop().map(|d| d.join("Honryuu.lnk")),
            uninstall_key: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Honryuu".into(),
            classes: "Software".into(),
            windows: r"Software\Microsoft\Windows\CurrentVersion".into(),
            real: true,
        })
    }

    #[cfg(feature = "testing")]
    pub fn get() -> Option<Place> {
        folder("HONRYUU_TEST_INSTALL").map(|f| Place::made_up(&f))
    }

    /// Everything inside one folder, and in a corner of its own in the registry.
    #[cfg(any(test, feature = "testing"))]
    pub fn made_up(at: &Path) -> Place {
        let corner = format!("Software\\Honryuu-test-setup-{}", at.file_name().unwrap_or_default().to_string_lossy());
        Place {
            program: at.join("Programs").join(APP),
            home: at.join("data"),
            window: at.join("window"),
            start_menu: at.join("start menu").join("Honryuu.lnk"),
            desktop: Some(at.join("desktop").join("Honryuu.lnk")),
            uninstall_key: format!("{corner}\\Uninstall\\Honryuu"),
            windows: format!("{corner}\\Windows"),
            classes: corner,
            real: false,
        }
    }

    pub fn exe(&self) -> PathBuf {
        self.program.join(EXE)
    }
    pub fn opens(&self) -> Entries {
        Entries::at(&self.classes)
    }
    pub fn startup(&self) -> Entry {
        Entry::at(&self.windows)
    }
}

fn folder(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute() && p.components().count() > 2)
}

/// It can have moved into OneDrive, so Windows is asked.
#[cfg(not(feature = "testing"))]
fn desktop() -> Option<PathBuf> {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT}};
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from).filter(|p: &PathBuf| Path::is_absolute(p))
    }
}
