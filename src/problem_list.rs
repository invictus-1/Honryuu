//! What can go wrong in Honryuu: a number that never changes, where it was, what happened, what to
//! try. These words are all the problem log ever says (see `problems.rs`).
//!
//! Stricter than in other apps, because of what a torrent app knows:
//! - Nothing about one torrent: no name, no ID, no size, no tracker, no web answer.
//! - Never how many: `Detail::Files` isn't used, and what can fail for many torrents at once is
//!   noted once for all of them (`tell` in `supervisor.rs`).
//! - Nothing that narrows down the VPN. "The VPN gave no port" isn't noted: few VPNs have ports.
//! - The download part in its box isn't trusted, so it can't write here or choose words or numbers.

pub const APP: &str = "Honryuu";

/// The app's own source files, the only names an entry may give as its place. A test compares them
/// with the folders in `SOURCES`.
pub const FILES: &[&str] = &[
    "adapters.rs", "blocklist.rs", "config.rs", "crypto.rs", "dns.rs", "feeds.rs", "feedxml.rs", "fetch.rs", "find.rs", "firewall.rs", "gate.rs", "hex.rs", "leak.rs", "lib.rs", "log.rs", "main.rs", "make.rs", "making.rs", "move_in.rs", "moving.rs", "natpmp.rs", "opens.rs", "power.rs",
    "problem_list.rs", "problems.rs", "problems_test.rs", "proto.rs", "rand.rs", "records.rs", "relocate.rs", "sandbox.rs", "search.rs", "sockets.rs", "startup.rs", "store.rs", "supervisor.rs", "tls.rs", "tray.rs", "update.rs", "view.rs", "wall.rs", "watch.rs", "watching.rs", "web.rs", "words.rs", "words_test.rs", "worker.rs",
];
#[cfg(test)]
pub const SOURCES: &[&str] = &["src", "app/src"];

crate::problems! {
    Crash = 1, "Inside Honryuu", "Something failed that shouldn't have.", "If it keeps happening, copy the report below and send it to whoever helps you with Honryuu.";
    ClosedUnexpectedly = 2, "The last time Honryuu was open", "It ended without closing. It crashed, or it was ended from outside, in Task Manager for example.", "If it keeps happening, look for other entries around the same time.";
    Page = 3, "Honryuu's window", "Part of the window stopped working.", "Close Honryuu and open it again.";
    PageMenu = 4, "Honryuu's window, the menu or the table", "Part of the window stopped working.", "Close Honryuu and open it again.";
    PageBook = 5, "Honryuu's window, the statistics or the history", "Part of the window stopped working.", "Close Honryuu and open it again.";
    PageRiver = 6, "Honryuu's window, the river", "The moving picture stopped working.", "Downloads aren't affected. Close Honryuu and open it again.";
    PageMoving = 7, "Honryuu's window, moving in from qBittorrent", "Part of the window stopped working.", "Close Honryuu and open it again. qBittorrent's own files aren't affected.";

    EngineMissing = 10, "Starting the download part", "One of Honryuu's own files is missing.", "An antivirus may have moved it. Installing Honryuu again brings it back.";
    EngineStart = 11, "Starting the download part", "It couldn't be started.", "Honryuu tries again by itself. If it stays, restart the PC, then install Honryuu again.";
    EngineBox = 12, "Starting the download part", "Windows didn't let Honryuu lock it in, so it wasn't started.", "Choose the download folder again in the settings. If that doesn't help, choose another one.";
    EngineCrashed = 13, "While downloading or sharing", "The download part stopped by itself.", "Honryuu starts it again. If it keeps happening, copy the report and send it to whoever helps you with Honryuu.";
    EngineSilent = 14, "While downloading or sharing", "The download part took too long to answer.", "Try again in a moment. If it stays, close Honryuu and open it again.";
    EngineVersion = 16, "Starting the download part", "Its program belongs to another version of Honryuu, so it wasn't started.", "An update may have stopped halfway, or an antivirus put an older file back. Installing Honryuu again puts the right one beside it.";
    EngineSlowEnd = 15, "Stopping the download part", "It took too long to stop.", "Nothing is lost. Some torrents may be checked again at the next start.";

    Connection = 20, "Connecting", "The VPN or the internet connection is on, but nothing gets through.", "Connect the VPN again, or choose another server in it. Without a VPN, check your internet connection.";
    OutsideVpn = 21, "Watching the connections", "Something tried to go past the VPN. It was stopped at once.", "Copy the report and send it to whoever helps you with Honryuu. This should never happen.";
    SocketCheck = 23, "Watching the connections", "Windows didn't show every connection. Honryuu stopped the download part.", "It tries again by itself. If this keeps happening, restart Windows.";
    Sleep = 22, "Watching for sleep", "Windows doesn't tell Honryuu when the PC goes to sleep.", "Honryuu notices it by the clock instead. Restarting the PC usually helps.";

    TorrentOpen = 30, "Adding a torrent", "The file couldn't be read.", "Check that it's still there and that its drive is connected.";
    TorrentDamaged = 31, "Adding a torrent", "The file is damaged, or isn't really a torrent.", "Get the file again.";
    TorrentRestore = 32, "Loading the list", "Something in the list couldn't be loaded.", "If a torrent is missing from your list, add it again.";
    MoveIn = 33, "Moving in from qBittorrent", "Something couldn't be brought over.", "Nothing is lost: it's still in qBittorrent. Try it again, or add it by hand.";

    Folder = 40, "The download folder", "The folder can't be used.", "Check that its drive is connected, or choose another folder in the settings.";
    DownloadWrite = 41, "Saving a download", "A file couldn't be read or written.", "Check that the disk isn't full and that no other program is using the file.";
    Unmarked = 43, "Saving a download", "Downloaded files couldn't be marked as coming from the internet on this drive.", "Some drives, like many USB sticks, can't keep that mark, so Windows doesn't warn when such a file is opened. Be careful with programs from there.";
    RecycleBin = 42, "Removing files", "Files couldn't be moved to the Recycle Bin.", "Another program may be using them. Close it and delete them by hand.";

    ProgressSave = 50, "Saving the list", "Some progress couldn't be saved.", "Check that the disk isn't full. At the next start some torrents may be checked again.";
    BookSave = 51, "Saving the statistics and the history", "They couldn't be saved.", "Check that the disk isn't full.";
    BookRead = 52, "Opening the statistics and the history", "They couldn't be opened any more, so new ones were started.", "This happens when Windows was installed again. The old files are still there.";
    SettingsSave = 53, "Saving the settings", "They couldn't be saved.", "Check that the disk isn't full.";
    BookKey = 55, "Opening the statistics and the history", "The key that protects them couldn't be saved, so new ones won't be kept.", "Check that the disk isn't full, then close Honryuu and open it again.";
    OpenWith = 56, "Opening torrent files and magnet links", "Windows didn't accept the change.", "Try it again in the settings. If that doesn't help, restart the PC first.";
    StartWith = 57, "Starting with Windows", "Windows didn't accept the change.", "Try it again in the settings. If that doesn't help, restart the PC first.";
    ClockIcon = 58, "The icon next to the clock", "It couldn't be shown.", "Downloads aren't affected. Starting Honryuu again brings the window back.";
    Moving = 59, "Moving or renaming a torrent", "Its files couldn't be moved.", "Nothing is lost. Check that both drives are connected, that the new folder has enough room, and that no other program uses the files. Then try again.";
    FirewallLock = 61, "The extra firewall lock", "It was there before, and now it's missing or changed.", "Check Windows Firewall, the four rules and your VPN setting.";
    LeakCheck = 65, "The leak check", "Its server couldn't be asked, or answered oddly.", "Nothing changed. Try again in a little while.";
    UpdateReach = 62, "Checking for updates", "GitHub couldn't be reached.", "Check that your VPN or internet connection is on, then try again in a little while.";
    UpdateRefused = 63, "Checking for updates", "What came back wasn't Honryuu's signed setup, so it wasn't used.", "Nothing was changed. Try again later.";
    UpdateStart = 64, "Installing an update", "The setup couldn't be saved or started.", "Check that the disk isn't full and try again. Nothing was changed.";
    WatchedFolder = 60, "The watched folder", "It couldn't be read.", "Check that its drive is connected, or choose another folder in the settings.";
    OldLogs = 54, "Cleaning up", "Log files of an older version couldn't be deleted.", "Close Honryuu and open it again. They hold more than they should.";
}
