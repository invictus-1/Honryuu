<img src="docs/social.jpg" width="100%" alt="Honryuu 奔流: torrents that only flow through your VPN. If the VPN drops, the river stands still. Beside it, Honryuu's window with a waterfall under the moon and a list of torrents.">

# 奔流 Honryuu

**Honryuu is a torrent app for Windows that only works through your VPN. If the VPN drops, everything stands still until it's back.**

> **There's no download yet.** Version 1.0 is finished and in daily use; the first release follows once that's gone well. Until then, you can [build it yourself on Windows](BUILDING.md).

![Honryuu in its autumn water: a list of torrents that fill up like water, with a light that says "Protected"](docs/window.jpg)

*Honryuu* (奔流) means *rushing stream*, the closest Japanese word to "torrent".

## No VPN, no torrents

At the first start you choose your VPN. From then on, the part that downloads gets only that one connection, and never your normal one.

- **The VPN drops:** all connections are closed and everything waits. The light turns red, and the water at the top stands still.
- **The VPN is back, also after sleep:** Honryuu connects again by itself.
- **Website names** are looked up through the VPN too, never past it.
- If your VPN hands out ports the usual way (NAT-PMP), Honryuu asks for one by itself. You can also type one in.
- **An extra lock, if you want one:** the setup can add firewall rules that let the downloading part out only through a VPN. Honryuu tells you if they go missing.
- **"What others see"** shows the address that strangers in a torrent see, so you can check it's your VPN's.

![Without a VPN: the light says "No VPN, everything stands still", and nothing goes up or down](docs/no-vpn.jpg)

## Careful with what strangers send

- **The part that talks to strangers is locked in a box.** It's a program of its own with very few rights. It can reach your downloads and the VPN, but not your documents.
- **Files that could harm your PC are marked when you add a torrent,** also when they're dressed up as something else. Magnet links and the watched folder show them as soon as the file list arrives, before anything downloads.
- **Your other files stay as they are.** If a name is already taken, the new download goes into "Name (2)".
- There's no web page for remote control, and nothing is ever started by itself after a download.

![Adding a torrent: you choose the files, and one is marked as a program dressed up as something else](docs/add.jpg)

## What it does

- Torrent files and magnet links, a watched folder, labels, search, and a queue
- Feeds with rules, and search through sources you add yourself, like Jackett or Prowlarr: Honryuu brings no sites of its own
- Makes torrents to share your own files, and takes block lists from a file
- Choose single files, download in order, move, rename, check again
- Speed limits, and a slower speed by the clock
- Stops sharing after an amount or a time you choose
- Moves in from qBittorrent: your torrents, their progress and your totals come along, and nothing is downloaded again
- Statistics, and a history that's locked to your Windows account. You can turn it off
- A password for the window, if others use your PC
- "Check for updates": only updates signed with the suite's key are installed

![Statistics in the Great wave water: amounts by hour, day, week, month and year, and a chart of the last 7 days](docs/statistics.jpg)

## Eight waters

Night river, Autumn evening, Petal raft, Winter light, Great wave, Fireflies, Neon canal and Lava. They move gently, and hold still if Windows' animations are off.

![All eight waters side by side](docs/waters.jpg)

All pictures show made-up torrents.

## Good to know

- No app can make you anonymous. Other people in a torrent see your VPN's address, and your VPN company sees your traffic.
- A downloaded file can still be harmful when you open it.
- Only download and share what you're allowed to.
- Honryuu has no ads, no account and no statistics about you. Besides torrents, it only goes online for what you set up or click, and only through your VPN. [SECURITY.md](SECURITY.md) lists everything.
- It runs on Windows 10 and 11, 64 bit.

## Building it

[BUILDING.md](BUILDING.md) has the steps. Honryuu is written in Rust and uses [libtorrent](https://libtorrent.org), with a few changes that tie every connection to the VPN.

## Part of the 生活 Suite

<a href="https://github.com/invictus-1/Seikatsu/releases/latest"><img src="https://raw.githubusercontent.com/invictus-1/Seikatsu/main/docs/banner.svg" width="100%" alt="Seikatsu: one home for the whole suite"></a>

Honryuu will be one of the apps in the 生活 Suite. [**Seikatsu**](https://github.com/invictus-1/Seikatsu) is the hub that installs them and keeps them up to date.

[GPLv3](LICENSE) with [additional terms](ADDITIONAL-TERMS.md) · [Security](SECURITY.md) · [Parts by others](licenses/others.txt)
