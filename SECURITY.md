# Security

Please report vulnerabilities privately through the repository's **Security > Report a vulnerability** page, not in a public issue.

## How Honryuu protects transfers

- **The VPN guard is on by default.** The worker binds to the selected adapter. Honryuu checks routes and sockets and pauses if the adapter disappears. Socket checks are periodic. Turning off the guard takes two confirmations and permits direct traffic. Someone without a VPN can choose that on the first start, after one warning, and the light then says "no VPN". The worker stays bound to the one adapter Windows uses for the internet. Choosing a VPN later turns the guard on.
- **A separate download worker** runs in a Windows AppContainer. It can access files and folders granted to it. Use a dedicated, empty download folder and keep unrelated files elsewhere.
- **Optional firewall rules** block the worker on wired and Wi-Fi connections. They can block TAP and do not cover mobile broadband. Honryuu warns about missing rules. Only setup changes them.
- **Files from strangers stay files.** Nothing is started after a download. Names that would lead out of a torrent's folder, device names and other tricks are refused. Files that could harm your PC are marked before anything is downloaded, also for magnet links and the watched folder. Downloaded files get Windows' "downloaded from the internet" mark.
- **Files and recovery.** Honryuu checks names, avoids occupied paths and records interrupted moves. A move can leave extra copies. Check both folders after a power cut. Removing files relies on Windows and its Recycle Bin settings. Keep backups of anything irreplaceable.
- **No door from outside.** There's no web page for remote control and no control from the phone. The window and the download part talk over pipes only they hold.
- **Online services.** The worker reads feeds and remote search sources you add. Check for updates uses GitHub and What others see uses icanhazip.com. Those checks use the selected VPN, or your own connection if you chose none. Setup may need to fetch WebView2 from Microsoft separately.
- **Jackett and Prowlarr are your own programs.** A search source on this PC is asked over this PC only, at the exact address and port you added. Those programs then search the sites themselves, outside Honryuu and outside its VPN protection, unless you set them up behind your VPN too.
- **Updates are signed.** An update is installed only if the suite's key signed exactly that version's setup and it's newer than yours. The key isn't on GitHub. It's checked on the very bytes that start, while no other program may change them.
- **Private things stay private.** The history is encrypted and tied to your Windows account. The list of problems holds fixed sentences only: no names, addresses or torrents. A password for the window keeps others out of it, but doesn't encrypt anything.

## Not covered

- Anonymity. Peers see the address you connect from. Providers may observe network activity.
- A file you download and then open yourself.
- The active list, transfer metadata, settings and files are separate from encrypted history. Windows may also retain Recent items and Quick Access entries after you forget history or remove the app.
- Malware that already runs on your PC with your rights or an administrator's.
- A VPN that leaks by itself, or the leak check's server telling something untrue.
