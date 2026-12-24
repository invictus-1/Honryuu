//! Settings of the download part, in a small "name=value" file.

use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use crate::adapters::Fingerprint;

/// No more torrents than this run at once, whatever the settings say. 50 went
/// through a VPN for half an hour without trouble, 400 made it drop.
pub const MOST: u32 = 50;

#[derive(Clone, Debug)]
pub struct Config {
    pub vpn: Fingerprint,
    /// "Only download through a VPN". On from the start.
    pub require_vpn: bool,
    /// Ask the VPN for a port over NAT-PMP.
    pub natpmp: bool,
    pub natpmp_gateway: Option<Ipv4Addr>,
    /// A port typed in by hand (0 = none). Used when NAT-PMP is off.
    pub manual_port: u16,
    pub download_dir: PathBuf,
    /// New torrent files in this folder are added by themselves (watch.rs).
    pub watch: bool,
    pub watch_dir: PathBuf,
    /// Off: they're added paused.
    pub watch_start: bool,
    pub dht: bool,
    /// Peer exchange: learning people from the ones already connected. Never for private torrents.
    pub pex: bool,
    /// Encrypted connections only (fewer people to connect to).
    pub require_encryption: bool,
    /// Speed limits in kB/s, 0 = none.
    pub down_limit: u32,
    pub up_limit: u32,
    /// The second, slower speed: switched on by hand, or by the clock.
    pub slow_on: bool,
    pub slow_down: u32,
    pub slow_up: u32,
    pub slow_plan: bool,
    /// Minutes since midnight. If `to` is earlier than `from` it runs past midnight.
    pub slow_from: u32,
    pub slow_to: u32,
    /// Bit 0 = Sunday ... bit 6 = Saturday: the days on which it starts.
    pub slow_days: u32,
    /// How many may download and share at the same time.
    pub active_downloads: u32,
    pub active_seeds: u32,
    /// When to stop sharing: percent of the size, and minutes. 0 = never.
    pub stop_percent: u32,
    pub stop_minutes: u32,
    /// Finished torrents that share no more leave the list after this many days. 0 = never.
    pub forget_days: u32,
    /// What closing the window does: 0 = ask, 1 = keep running next to the clock, 2 = end.
    pub on_close: u32,
    /// Remember every torrent that was ever in the list (encrypted).
    pub history: bool,
    /// Labels with a folder of their own, inside the download folder and named like the label. A
    /// torrent added with one goes there.
    pub label_folders: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            vpn: Fingerprint::default(),
            require_vpn: true,
            natpmp: true,
            natpmp_gateway: None,
            manual_port: 0,
            download_dir: PathBuf::new(),
            watch: false,
            watch_dir: PathBuf::new(),
            watch_start: true,
            dht: true,
            pex: true,
            require_encryption: false,
            down_limit: 0,
            up_limit: 0,
            slow_on: false,
            slow_down: 500,
            slow_up: 200,
            slow_plan: false,
            slow_from: 8 * 60,
            slow_to: 17 * 60,
            slow_days: 127,
            active_downloads: 5,
            active_seeds: 10,
            stop_percent: 0,
            stop_minutes: 0,
            forget_days: 0,
            on_close: 0,
            history: true,
            label_folders: Vec::new(),
        }
    }
}

pub const NUMBERS: [&str; 13] = [
    "down_limit", "up_limit", "slow_down", "slow_up", "slow_from", "slow_to", "slow_days", "active_downloads", "active_seeds", "stop_percent", "stop_minutes", "on_close", "forget_days",
];

fn parse_bool(v: &str) -> Option<bool> {
    match v {
        "true" | "on" | "1" => Some(true),
        "false" | "off" | "0" => Some(false),
        _ => None,
    }
}

impl Config {
    /// The settings that are plain numbers, by name.
    pub fn number(&mut self, name: &str) -> Option<&mut u32> {
        Some(match name {
            "down_limit" => &mut self.down_limit,
            "up_limit" => &mut self.up_limit,
            "slow_down" => &mut self.slow_down,
            "slow_up" => &mut self.slow_up,
            "slow_from" => &mut self.slow_from,
            "slow_to" => &mut self.slow_to,
            "slow_days" => &mut self.slow_days,
            "active_downloads" => &mut self.active_downloads,
            "active_seeds" => &mut self.active_seeds,
            "stop_percent" => &mut self.stop_percent,
            "stop_minutes" => &mut self.stop_minutes,
            "forget_days" => &mut self.forget_days,
            "on_close" => &mut self.on_close,
            _ => return None,
        })
    }

    /// Whether the slower speed counts at this moment. day: 0 = Sunday.
    pub fn slow_at(&self, day: u32, minute: u32) -> bool {
        if self.slow_on {
            return true;
        }
        if !self.slow_plan || self.slow_from == self.slow_to {
            return false;
        }
        let on = |d: u32| self.slow_days & (1 << (d % 7)) != 0;
        if self.slow_from < self.slow_to {
            on(day) && minute >= self.slow_from && minute < self.slow_to
        } else {
            (on(day) && minute >= self.slow_from) || (on(day + 6) && minute < self.slow_to)
        }
    }

    /// "I don't use a VPN": the guard is off and no VPN was ever chosen. Turning the guard off with
    /// a VPN chosen is something else, and feeds and searches keep to that VPN then.
    pub fn without_vpn(&self) -> bool {
        !self.require_vpn && self.vpn.guid.is_empty()
    }

    /// A live command may never replace a decision that needs a new worker.
    pub fn accepts_live(&self, next: &Self) -> bool {
        self.require_vpn == next.require_vpn && self.vpn == next.vpn
            && self.download_dir == next.download_dir && self.natpmp == next.natpmp
            && self.natpmp_gateway == next.natpmp_gateway && self.manual_port == next.manual_port
    }

    pub fn path(home: &Path) -> PathBuf {
        home.join("engine.conf")
    }

    /// A newer Honryuu may have written the file, so one odd line never costs the other settings: an
    /// unknown name is skipped, and a value it can't read becomes the default, or "on" if it protects.
    /// Only a missing folder is an error, or a missing VPN while the guard is on.
    pub fn load(home: &Path) -> Result<Config, String> {
        let text = fs::read_to_string(Self::path(home))
            .map_err(|e| format!("can't read {}: {e}", Self::path(home).display()))?;
        let c = Self::lines(&text);
        if c.vpn.guid.is_empty() && c.require_vpn {
            return Err("no VPN chosen yet: run `honryuu-engine choose`".into());
        }
        if c.download_dir.as_os_str().is_empty() {
            return Err("no download folder set".into());
        }
        Ok(c)
    }

    /// The same at the start: a backup or a virus scanner that holds the file is done in a moment.
    pub fn load_patiently(home: &Path) -> Result<Config, String> {
        for _ in 0..30 {
            if !matches!(Self::before(home), Before::Busy) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Self::load(home)
    }

    pub fn before(home: &Path) -> Before {
        let bytes = match fs::read(Self::path(home)) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Before::Nothing,
            Err(_) => return Before::Busy,
        };
        if let Ok(c) = Self::load(home) {
            return Before::Settings(Box::new(c));
        }
        let text = String::from_utf8_lossy(&bytes);
        let says = |line: &str| text.lines().any(|l| l == line);
        let mut left = Self::lines(&text);
        // Chosen anew by somebody. Until then the guard is wanted.
        (left.vpn, left.require_vpn, left.download_dir) = (Fingerprint::default(), true, PathBuf::new());
        // Nothing starts by itself or is written down because of a line that got lost.
        (left.watch, left.watch_dir) = (false, PathBuf::new());
        left.history &= says("history=true");
        Before::Damaged { no_vpn: says("vpn_guid=") && says("vpn_name=") && says("require_vpn=false"), left: Box::new(left) }
    }

    /// For somebody who chooses a VPN, or none, and a folder: the settings they had, None at the first
    /// start. Settings that are there and can't be read are never taken for a first start: they stay
    /// where they are, or beside the new ones, and "I don't use a VPN" counts only if they say it too.
    pub fn to_change(home: &Path, no_vpn: bool) -> Result<Option<Config>, String> {
        match Self::before(home) {
            Before::Nothing => Ok(None),
            Before::Busy => Err("Honryuu's settings can't be read right now. Another program may be using them. Nothing was changed: try again in a moment.".into()),
            Before::Settings(c) if no_vpn && !c.without_vpn() => Err("Turn off “Only download through a VPN” in the settings instead.".into()),
            Before::Settings(c) => Ok(Some(*c)),
            Before::Damaged { no_vpn: false, .. } if no_vpn => Err(format!(
                "Honryuu's old settings are damaged, so it can't tell whether you had chosen a VPN, and it won't start without one. Connect your VPN and choose it here. If you never used one, close Honryuu, move the file engine.conf out of {} and open it again.",
                home.display()
            )),
            Before::Damaged { left, .. } => {
                fs::copy(Self::path(home), home.join(DAMAGED)).map_err(|_| "A copy of the old settings couldn't be kept, so nothing was changed. Is the disk full?")?;
                Ok(Some(*left))
            }
        }
    }

    fn lines(text: &str) -> Config {
        let mut c = Config::default();
        for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let flag = |x: &mut bool| *x = parse_bool(v).unwrap_or(*x);
            match k {
                "vpn_guid" => c.vpn.guid = v.to_string(),
                "vpn_name" => c.vpn.friendly_name = v.to_string(),
                "vpn_description" => c.vpn.description = v.to_string(),
                "vpn_type" => c.vpn.if_type = v.parse().unwrap_or_default(),
                // These two protect.
                "require_vpn" => c.require_vpn = parse_bool(v).unwrap_or(true),
                "require_encryption" => c.require_encryption = parse_bool(v).unwrap_or(true),
                "natpmp" => flag(&mut c.natpmp),
                "natpmp_gateway" => c.natpmp_gateway = v.parse().ok(),
                "manual_port" => c.manual_port = v.parse().unwrap_or_default(),
                "history" => flag(&mut c.history),
                "download_dir" => c.download_dir = PathBuf::from(v),
                "watch" => flag(&mut c.watch),
                "watch_dir" => c.watch_dir = PathBuf::from(v),
                "watch_start" => flag(&mut c.watch_start),
                "dht" => flag(&mut c.dht),
                "pex" => flag(&mut c.pex),
                "slow_on" => flag(&mut c.slow_on),
                "slow_plan" => flag(&mut c.slow_plan),
                "label_folder" => {
                    if let Some(l) = crate::store::label(v).filter(|l| Self::folder_name_ok(l) && c.label_folders.len() < 30 && !c.label_folders.contains(l)) {
                        c.label_folders.push(l);
                    }
                }
                _ => {
                    if let Some(x) = c.number(k) {
                        *x = v.parse().unwrap_or(*x);
                    }
                }
            }
        }
        // Older versions allowed more.
        c.active_downloads = c.active_downloads.min(MOST);
        c.active_seeds = c.active_seeds.min(MOST);
        c
    }

    /// Whether a label can be a folder's name.
    pub fn folder_name_ok(label: &str) -> bool {
        crate::relocate::name_for_disk(label).is_ok() && !label.is_empty() && !label.starts_with('.')
    }

    /// Where a torrent with these labels goes: the folder of the first of them that has one.
    pub fn folder_for(&self, labels: &[String]) -> PathBuf {
        labels.iter().find(|l| self.label_folders.contains(l)).map_or_else(|| self.download_dir.clone(), |l| self.download_dir.join(l))
    }

    pub fn save(&self, home: &Path) -> std::io::Result<()> {
        let gw = self.natpmp_gateway.map(|g| g.to_string()).unwrap_or_default();
        let mut text = format!(
            "# Honryuu download part settings\n\
             vpn_guid={}\nvpn_name={}\nvpn_description={}\nvpn_type={}\n\
             require_vpn={}\nnatpmp={}\nnatpmp_gateway={}\nmanual_port={}\n\
             download_dir={}\ndht={}\nrequire_encryption={}\n",
            self.vpn.guid,
            self.vpn.friendly_name,
            self.vpn.description,
            self.vpn.if_type,
            self.require_vpn,
            self.natpmp,
            gw,
            self.manual_port,
            self.download_dir.display(),
            self.dht,
            self.require_encryption
        );
        text.push_str(&format!("slow_on={}\nslow_plan={}\nhistory={}\npex={}\n", self.slow_on, self.slow_plan, self.history, self.pex));
        text.push_str(&format!("watch={}\nwatch_dir={}\nwatch_start={}\n", self.watch, self.watch_dir.display(), self.watch_start));
        for l in &self.label_folders {
            text.push_str(&format!("label_folder={l}\n"));
        }
        let mut me = self.clone();
        for k in NUMBERS {
            text.push_str(&format!("{k}={}\n", me.number(k).map(|x| *x).unwrap_or(0)));
        }
        fs::create_dir_all(home)?;
        // Never a half-written file, also if the power goes out.
        crate::store::try_replace(&Self::path(home), text.as_bytes(), true)
    }
}

/// The settings that couldn't be read any more, kept beside the new ones.
const DAMAGED: &str = "engine-damaged.conf";

/// What the file with the settings is like.
pub enum Before {
    /// There is none: the first start.
    Nothing,
    /// It's there, but another program holds it.
    Busy,
    /// `no_vpn`: it still says that no VPN was ever chosen. `left`: what else can be read in it.
    Damaged { no_vpn: bool, left: Box<Config> },
    Settings(Box<Config>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_cant_be_read_are_no_first_start() {
        use std::os::windows::fs::OpenOptionsExt;
        let home = std::env::temp_dir().join(format!("honryuu-conf-unread-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        assert!(Config::to_change(&home, true).unwrap().is_none(), "the first start");
        let mut c = Config { download_dir: "D:\\T".into(), down_limit: 300, history: false, watch: true, watch_dir: "D:\\New".into(), ..Config::default() };
        (c.vpn.guid, c.vpn.friendly_name) = ("{x}".into(), "Mine".into());
        c.save(&home).unwrap();
        let file = Config::path(&home);
        // Held by another program: nothing may be chosen over it.
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        assert!(Config::to_change(&home, true).is_err() && Config::to_change(&home, false).is_err());
        drop(lock);
        assert_eq!(Config::to_change(&home, false).unwrap().unwrap().down_limit, 300);
        assert!(Config::to_change(&home, true).is_err(), "a VPN was chosen");
        // Damaged. Also if just the VPN's line is gone, and the guard was off.
        c.require_vpn = false;
        c.save(&home).unwrap();
        let good = fs::read(&file).unwrap();
        let mut odd = good.clone();
        let at = odd.windows(9).position(|w| w == b"vpn_guid=").unwrap();
        odd[at..at + 12].fill(0xff);
        for bad in [odd.clone(), vec![0; 300], Vec::new(), good[..40].to_vec()] {
            fs::write(&file, &bad).unwrap();
            assert!(Config::load(&home).is_err());
            assert!(Config::to_change(&home, true).is_err(), "never without the VPN by itself");
            assert_eq!(fs::read(&file).unwrap(), bad);
            let c = Config::to_change(&home, false).unwrap().unwrap();
            assert!(c.require_vpn && c.vpn.guid.is_empty() && !c.watch && !c.history);
            assert_eq!(fs::read(home.join(DAMAGED)).unwrap(), bad);
        }
        fs::write(&file, &odd).unwrap();
        assert_eq!(Config::to_change(&home, false).unwrap().unwrap().down_limit, 300, "what can be read stays");
        // Somebody who never had one isn't locked out by one odd letter.
        c.vpn = Fingerprint::default();
        c.save(&home).unwrap();
        fs::write(&file, [&fs::read(&file).unwrap()[..], &[0xff]].concat()).unwrap();
        assert!(Config::load(&home).is_err() && Config::to_change(&home, true).unwrap().is_some());
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn live_changes_cannot_undo_a_new_vpn_choice() {
        let current = Config::default();
        let mut old = current.clone();
        old.slow_on = !current.slow_on;
        assert!(current.accepts_live(&old));
        old.require_vpn = false;
        assert!(!current.accepts_live(&old));
        assert!(!old.accepts_live(&current));
        old.require_vpn = true;
        old.vpn.guid = "another".into();
        assert!(!current.accepts_live(&old));
    }

    #[test]
    fn saved_and_read_back() {
        let home = std::env::temp_dir().join(format!("honryuu-conf-{}", std::process::id()));
        let mut c = Config { download_dir: "C:\\somewhere\\水".into(), slow_plan: true, watch: true, watch_dir: "D:\\New = 水".into(), watch_start: false, ..Config::default() };
        c.vpn.guid = "{x}".into();
        for (i, k) in NUMBERS.iter().enumerate() {
            *c.number(k).unwrap() = 10 + i as u32;
        }
        c.save(&home).unwrap();
        let mut d = Config::load(&home).unwrap();
        for (i, k) in NUMBERS.iter().enumerate() {
            assert_eq!(*d.number(k).unwrap(), 10 + i as u32);
        }
        (c.active_downloads, c.active_seeds) = (100, 200);
        c.save(&home).unwrap();
        let old = Config::load(&home).unwrap();
        assert_eq!((old.active_downloads, old.active_seeds), (MOST, MOST));
        assert!(d.slow_plan && d.require_vpn && d.download_dir == c.download_dir);
        assert!(d.watch && d.watch_dir == c.watch_dir && !d.watch_start);
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn no_vpn_is_a_choice_and_never_an_accident() {
        let home = std::env::temp_dir().join(format!("honryuu-conf-none-{}", std::process::id()));
        let mut c = Config { download_dir: "C:\\somewhere".into(), require_vpn: false, ..Config::default() };
        c.save(&home).unwrap();
        assert!(Config::load(&home).unwrap().without_vpn());
        // The guard on, or a line it can't read: without a VPN nothing starts.
        for line in ["require_vpn=true", "require_vpn=no?", ""] {
            let text = fs::read_to_string(Config::path(&home)).unwrap();
            fs::write(Config::path(&home), text.replace("require_vpn=false", line)).unwrap();
            assert!(Config::load(&home).is_err(), "{line}");
            c.save(&home).unwrap();
        }
        // Switched off with a VPN chosen isn't the same.
        c.vpn.guid = "{x}".into();
        assert!(!c.without_vpn());
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn a_label_can_have_its_own_folder_inside_the_download_folder() {
        let home = std::env::temp_dir().join(format!("honryuu-conf-labels-{}", std::process::id()));
        let mut c = Config { download_dir: "D:\\T".into(), label_folders: vec!["Films".into(), "音楽 2".into()], ..Config::default() };
        c.vpn.guid = "{x}".into();
        c.save(&home).unwrap();
        // Odd ones written by hand never get in: not a folder's name, a way out, or twice.
        let text = fs::read_to_string(Config::path(&home)).unwrap() + "label_folder=..\\x\nlabel_folder=a:b\nlabel_folder=CON\nlabel_folder=Films\nlabel_folder=.hidden\n";
        fs::write(Config::path(&home), text).unwrap();
        let d = Config::load(&home).unwrap();
        assert_eq!(d.label_folders, ["Films", "音楽 2"]);
        assert_eq!(d.folder_for(&["Linux".into(), "音楽 2".into()]), Path::new("D:\\T\\音楽 2"));
        assert_eq!(d.folder_for(&["Linux".into()]), Path::new("D:\\T"));
        assert_eq!(d.folder_for(&[]), Path::new("D:\\T"));
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn what_it_cant_read_costs_only_that_setting() {
        let home = std::env::temp_dir().join(format!("honryuu-conf-odd-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let load = |text: &str| {
            fs::write(Config::path(&home), text).unwrap();
            Config::load(&home)
        };
        let good = "vpn_guid={x}\ndownload_dir=D:\\水\n";
        // Written by a newer one.
        let c = load(&format!("{good}something_new=1\nno name\nhistory=false\ndown_limit=300\nactive_seeds=7\n")).unwrap();
        assert!(!c.history && c.down_limit == 300 && c.active_seeds == 7 && c.vpn.guid == "{x}");
        let names = ["vpn_type", "require_vpn", "require_encryption", "natpmp", "natpmp_gateway", "manual_port", "history", "watch", "watch_start", "dht", "pex", "slow_on", "slow_plan"];
        for bad in ["", "maybe", "-1", "99999999999"] {
            let odd: String = names.iter().chain(&NUMBERS).map(|k| format!("{k}={bad}\n")).collect();
            let mut c = load(&format!("{good}{odd}")).unwrap();
            assert!(c.require_vpn && c.require_encryption, "{bad}");
            let mut d = Config::default();
            assert!(NUMBERS.iter().all(|k| *c.number(k).unwrap() == *d.number(k).unwrap()), "{bad}");
            assert_eq!((c.natpmp, c.natpmp_gateway, c.manual_port, c.history, c.watch, c.watch_start, c.dht, c.slow_on, c.slow_plan), (d.natpmp, None, 0, d.history, d.watch, d.watch_start, d.dht, d.slow_on, d.slow_plan), "{bad}");
            assert_eq!(c.pex, d.pex, "{bad}");
        }
        for missing in ["", "vpn_guid={x}\n", "download_dir=D:\\x\n", "vpn_guid=\ndownload_dir=D:\\x\n"] {
            assert!(load(missing).is_err(), "{missing}");
        }
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn slower_speed_by_the_clock() {
        let mut c = Config { slow_plan: true, slow_from: 8 * 60, slow_to: 17 * 60, slow_days: 0b0111110, ..Config::default() };
        assert!(c.slow_at(1, 8 * 60) && !c.slow_at(1, 17 * 60) && !c.slow_at(0, 9 * 60));
        // Friday night into Saturday.
        (c.slow_from, c.slow_to, c.slow_days) = (22 * 60, 6 * 60, 1 << 5);
        assert!(c.slow_at(5, 23 * 60) && c.slow_at(6, 5 * 60) && !c.slow_at(5, 5 * 60) && !c.slow_at(6, 23 * 60));
        (c.slow_from, c.slow_to, c.slow_days) = (22 * 60, 6 * 60, 1 << 6);
        assert!(c.slow_at(0, 60)); // Saturday night into Sunday
        c.slow_plan = false;
        assert!(!c.slow_at(0, 60));
        c.slow_on = true;
        assert!(c.slow_at(3, 0));
    }
}
