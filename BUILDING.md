# Building Honryuu

Only for Windows 10 or 11, 64 bit. Everything that isn't ours stays outside the repository, in `%USERPROFILE%\Dev\honryuu-deps`.

## Needed

- Visual Studio 2022 (Community is enough) with the C++ desktop tools
- Rust (stable, MSVC)
- CMake and Ninja. `build-engine.cmd` looks for them in the script folder of Python 3.12 (`pip install cmake ninja`)
- Git for Windows, for its `patch`

## 1. The sources

[engine/SOURCES.md](engine/SOURCES.md) lists the four archives with their checksums. Check each one, then unpack it into its own new, empty folder:

| Archive | Ends up as |
|---|---|
| libtorrent 2.1.3 | `honryuu-deps\src\libtorrent\libtorrent-rasterbar-2.1.3` |
| Boost 1.92.0 | `honryuu-deps\src\boost\boost-1.92.0` |
| OpenSSL 3.5.10 | `honryuu-deps\src\openssl\openssl-3.5.10` |
| Strawberry Perl 5.42.3 | `honryuu-deps\tools\perl` |

## 2. Our changes to libtorrent and Boost

Honryuu's protection needs them, so don't build without them:

1. `0001` ties every connection to the VPN's adapter and address.
2. `0002` looks names up only through us, never through Windows.
3. `0003` refuses file names that Windows takes for devices.
4. `0004` counts uTP traffic for the statistics.
5. `0005` to `0007` are for Boost: without them a connection that closes at the wrong moment can end the download part.

In Git Bash, from this repository:

```bash
repo="$PWD"
cd "$USERPROFILE/Dev/honryuu-deps/src/libtorrent/libtorrent-rasterbar-2.1.3"
for p in "$repo"/engine/patches/000[1-4]*.patch; do patch -p1 --binary < "$p" || break; done
cd "$USERPROFILE/Dev/honryuu-deps/src/boost/boost-1.92.0"
for p in "$repo"/engine/patches/000[5-7]*.patch; do patch -p1 --binary < "$p" || break; done
```

## 3. OpenSSL, once

```powershell
scripts\build-openssl.cmd openssl-1
```

It ends with `OPENSSL-OK`. The name at the end is that of a new build folder.

## 4. The download part

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-all.ps1
```

This needs the folders `bin` and `testdata\peer`. It builds libtorrent with our wall around it, then the Rust programs, and ends with `BUILD-OK`. The first time Cargo has to fetch the crates: run `cargo fetch` here and in `app` before it.

Always build with `scripts\cargo.ps1` instead of `cargo`: it keeps the names of your folders, and with them your Windows name, out of the programs.

## 5. The window

```powershell
powershell -ExecutionPolicy Bypass -File scripts\cargo.ps1 build --release --manifest-path app\Cargo.toml
```

Copy `app\target\release\honryuu.exe` to `bin\Honryuu.exe`, next to `honryuu-engine.exe`.

Builds with `--features testing` write private details into log files and open a debug port. They are only for tests.
