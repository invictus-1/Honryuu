# Where these files came from

Downloaded 2026-12-11, each from the project's own GitHub release page. Every file matched GitHub's SHA-256, and also the project's own checksum file where there is one.

| File | From | SHA-256 | Also checked against |
|---|---|---|---|
| libtorrent/libtorrent-rasterbar-2.1.3.tar.gz | github.com/arvidn/libtorrent, release v2.1.3 | de05681acc564651211b4351af7d633a7a225587f0604611d657729dec299ae6 | (no separate file) |
| boost/boost-1.92.0-b2-nodocs.tar.gz | github.com/boostorg/boost, release boost-1.92.0 | e2a814b3a158ab482c7a3d330f8bf5a7a8423d258a4e2fb396996e00fcee2111 | boost-1.92.0-b2-nodocs.tar.gz.txt |
| openssl/openssl-3.5.10.tar.gz | github.com/openssl/openssl, release openssl-3.5.10 (LTS) | 809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03 | openssl-3.5.10.tar.gz.sha256 |
| strawberry-perl/strawberry-perl-5.42.3.1-64bit-portable.zip | github.com/StrawberryPerl/Perl-Dist-Strawberry, release SP_54231_64bit | 6a081a811781c30aca51dbc036afd93092af91e3297901f02c17043795a10690 | (no separate file) |

Strawberry Perl is only for building OpenSSL. It isn't part of Honryuu.

When unpacking: give each archive its own new, empty folder, and don't run anything from inside those folders except the builds themselves.

The files in `patches` are applied in their order: `patch -p1 --binary < patches/000N-….patch`. Those with `boost` in their name belong to Boost, all others to libtorrent.

`0005` to `0007`: the engine runs with Windows' strict handle checks, where using a closed socket ends the program. Boost does that in three places where it is harmless otherwise: its waiting thread can ask about a socket closed in that moment (`honryuu-testpeer reopen-check`), and a call that came through just as it was given up is still set up afterwards (`honryuu-testpeer hangup-check`). Both tests fail without the patches. The third is only seen in the code, not tried: a caller hangs up at once, and the listening socket is closed before it's told to wait for the next one.
