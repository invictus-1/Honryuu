# Security

Please report vulnerabilities privately through the repository's **Security > Report a vulnerability** page, not in a public issue.

## What Honryuu guarantees

- **No VPN, no torrents.** The part that downloads may only use the VPN you chose. If the VPN drops, its connections are closed and everything waits until the VPN is back. Website names are looked up through the VPN too. Windows itself is asked which connections the part has, and any that isn't on the VPN is closed. This can be switched off only through two warnings, and the light then says "No VPN" for as long as it's off.
- **The part that talks to strangers is locked in a box.** It's a program of its own in a Windows AppContainer with very few rights: it can reach the download folder and the VPN, but not your documents. Everything it says is checked again by the main part, which never trusts it.
- **An extra lock, if you want one.** The setup can add firewall rules that let the boxed part out only through a VPN. Honryuu says so if they go missing or are changed, and never changes the firewall itself.
- **Files from strangers stay files.** Nothing is started after a download. Names that would lead out of a torrent's folder, device names and other tricks are refused. Files that could harm your PC are marked before anything is downloaded, also for magnet links and the watched folder. Downloaded files get Windows' "downloaded from the internet" mark.
- **Your other files stay as they are.** A new download never writes over a file that's already there. Removing a torrent with its files only moves that torrent's own files to the Recycle Bin. Moving keeps a note on the disk, so a power cut in the middle loses nothing.
- **No door from outside.** There's no web page for remote control and no control from the phone. The window and the download part talk over pipes only they hold.
- **Online only through the VPN.** Besides torrents, Honryuu goes online only for what you set up or click: the feeds you added and the search sources you added are asked by the boxed part, "Check for updates" asks GitHub, and "What others see" asks icanhazip.com. All of them go through the VPN only, or not at all. Honryuu brings no feeds and no search sites of its own.
- **Jackett and Prowlarr are your own programs.** A search source on this PC is asked over this PC only, at the exact address and port you added. Those programs then search the sites themselves, outside Honryuu and outside its VPN protection, unless you set them up behind your VPN too.
- **Updates are signed.** An update is installed only if the suite's key signed exactly that version's setup and it's newer than yours. The key isn't on GitHub. It's checked on the very bytes that start, while no other program may change them.
- **Private things stay private.** The history is encrypted and tied to your Windows account. The list of problems holds fixed sentences only: no names, addresses or torrents. A password for the window keeps others out of it, but doesn't encrypt anything.

## Not covered

- Anonymity. Other people in a torrent see your VPN's address, and your VPN company sees your traffic.
- A file you download and then open yourself.
- What Windows itself remembers: a .torrent you open or pick in a file window can show up in Windows' recent files and Quick Access, also after "Forget history".
- Malware that already runs on your PC with your rights or an administrator's.
- A VPN that leaks by itself, or the leak check's server telling something untrue.
