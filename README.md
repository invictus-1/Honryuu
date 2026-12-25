<img src="docs/banner.svg" width="100%" alt="Honryuu 奔流 · A torrent client for Windows with a VPN guard">

# 奔流 Honryuu

**Honryuu is a torrent client for 64-bit Windows 10 and 11.** VPN protection is on by default. Choose your VPN and a dedicated download folder before adding files.

**[Download Honryuu for Windows](https://github.com/invictus-1/Honryuu/releases/latest)** and open the setup. It installs for your Windows account only and needs no administrator. You can also [build it yourself](BUILDING.md).

![Autumn evening with water filling the rows and a Protected light](docs/window.jpg)

*Honryuu* (奔流) means *rushing stream*, the closest Japanese word to "torrent".

## Installation

1. Use the setup from [Honryuu releases](https://github.com/invictus-1/Honryuu/releases). Check the publisher and source before opening it.
2. Pick a water and choose **Install**. Windows may need the Microsoft Edge WebView2 Runtime. The extra firewall rules are optional. Adding or removing them needs administrator approval.
3. Connect your VPN and select its adapter in Honryuu. Without a VPN, choose **I don't use a VPN**: everyone you connect to then sees your own internet address, and Honryuu says so before it starts. Pick an empty local folder just for downloads. Keep private files elsewhere. Check the connection light before you add anything.

![Setup with the Night river and the optional choice of waters](docs/setup.jpg)

If antivirus software flags the setup, leave it blocked. Check where the file came from and report the product, detection name and release version privately through [Security](SECURITY.md). Keep your protection on.

## How the VPN guard works

With protection on, Honryuu binds transfers to the adapter you selected. Turning protection off takes two confirmations and can expose your usual internet address. If you chose **I don't use a VPN**, the light says so all the time; choose a VPN in the settings later and protection is on from then on.

- **If the VPN drops**, Honryuu pauses transfers and shows a warning.
- **After reconnecting or waking**, it checks the adapter again. If Windows gives a replacement adapter a new ID, select it again even when the name is unchanged.
- Honryuu uses the VPN for name lookups while protected. A local search service such as Jackett or Prowlarr manages its own connections. Configure its VPN separately.
- If your VPN hands out ports the usual way (NAT-PMP), Honryuu asks for one by itself. You can also type one in.
- **The optional firewall rules** block the download worker on wired and Wi-Fi connections. They do not cover mobile broadband and can block OpenVPN TAP adapters. Leave them out if you use no VPN: they would block every download.
- **What others see** asks an external service for the address it sees over the VPN. That checks one connection at one moment.

![The red No VPN light and idle transfers](docs/no-vpn.jpg)

## Careful with what strangers send

- The download worker runs in a separate Windows AppContainer. It can access folders you grant to it.
- **Files that could harm your PC are marked when you add a torrent,** also when they're dressed up as something else. Magnet links and the watched folder show them as soon as the file list arrives, before anything downloads.
- If a name is taken, Honryuu looks for a new name such as “Name (2)”. Keep the originals until you have checked any moved files. Interrupted moves may leave extra copies.
- There's no web page for remote control, and nothing is ever started by itself after a download.

![Choosing files with a warning about a disguised program](docs/add.jpg)

## What it does

- Torrent files and magnet links, a watched folder, labels, search, and a queue
- Feeds with rules and search through sources you add yourself, such as Jackett or Prowlarr
- Makes torrents to share your own files, and takes block lists from a file
- Choose single files, download in order, move, rename, check again
- Speed limits, and a slower speed by the clock
- Stops sharing after an amount or a time you choose
- Import supported torrents, progress and totals from qBittorrent. Keep the originals until you check the results.
- Statistics, and a history that's locked to your Windows account. You can turn it off
- An optional window password. It protects the interface. It does not encrypt your downloaded files or the whole list.
- Seven languages: English, German, Spanish, Russian, Chinese, Japanese and Korean. It takes the language of Windows, and the settings have the choice
- Check for updates accepts only updates signed with the suite’s key

![Great wave statistics and totals for the last seven days](docs/statistics.jpg)

## Eight waters

Night river, Autumn evening, Petal raft, Winter light, Great wave, Fireflies, Neon canal and Lava. They move gently, and hold still if Windows' animations are off.

![All eight waters side by side](docs/waters.jpg)

All pictures show made-up torrents.

## Good to know

- No app can make you anonymous. Peers see the address you connect from. Your VPN provider can observe traffic through its service.
- A downloaded file can still be harmful when you open it.
- Download to a drive formatted as NTFS: an internal disk, or an external or USB drive. FAT32 and exFAT drives are refused, and Windows virtual disks (VHD, VHDX) don't work as a download place.
- Only download and share what you're allowed to.
- Honryuu has no ads or account. See [Security](SECURITY.md) for connections, privacy and what Windows may remember.
- It runs on Windows 10 and 11, 64 bit.

## Building it

[BUILDING.md](BUILDING.md) has the steps. Honryuu is written in Rust and uses [libtorrent](https://libtorrent.org), with a few changes that tie every connection to the VPN.

## Part of the 生活 Suite

<a href="https://github.com/invictus-1/Seikatsu/releases/latest"><img src="https://raw.githubusercontent.com/invictus-1/Seikatsu/main/docs/banner.svg" width="100%" alt="Seikatsu: one home for the whole suite"></a>

[**Seikatsu**](https://github.com/invictus-1/Seikatsu) is the hub for the 生活 Suite. It can get Honryuu and tell you about updates.

[GPLv3](LICENSE) with [additional terms](ADDITIONAL-TERMS.md) · [Security](SECURITY.md) · [Parts by others](licenses/others.txt)
