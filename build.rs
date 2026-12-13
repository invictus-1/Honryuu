// Links the native part: Honryuu's wall, libtorrent and OpenSSL, all static.
// They are built by scripts/build-openssl.cmd and scripts/build-engine.cmd.
fn main() {
    if std::env::var_os("CARGO_FEATURE_ENGINE").is_none() {
        return; // the window: nothing native to link
    }
    let deps = std::env::var("HONRYUU_DEPS")
        .unwrap_or_else(|_| format!("{}/Dev/honryuu-deps", std::env::var("USERPROFILE").unwrap_or_default().replace('\\', "/")));
    println!("cargo:rerun-if-env-changed=HONRYUU_DEPS");
    println!("cargo:rustc-link-search=native={deps}/build/engine");
    println!("cargo:rustc-link-search=native={deps}/build/engine/libtorrent");
    println!("cargo:rustc-link-search=native={deps}/out/openssl/lib");
    println!("cargo:rustc-link-lib=static=honryuu_wall");
    println!("cargo:rustc-link-lib=static=torrent-rasterbar");
    println!("cargo:rustc-link-lib=static=libssl");
    println!("cargo:rustc-link-lib=static=libcrypto");
    for lib in ["ws2_32", "mswsock", "iphlpapi", "crypt32", "advapi32", "bcrypt", "userenv", "rpcrt4", "ntdll", "dbghelp"] {
        println!("cargo:rustc-link-lib=dylib={lib}");
    }
    // OpenSSL only touches user32 when it reports a fatal error. Loading it
    // late keeps the boxed worker free of the window system.
    println!("cargo:rustc-link-lib=dylib=user32");
    println!("cargo:rustc-link-lib=dylib=delayimp");
    println!("cargo:rustc-link-arg=/DELAYLOAD:user32.dll");
    for f in ["build/engine/honryuu_wall.lib", "build/engine/libtorrent/torrent-rasterbar.lib"] {
        println!("cargo:rerun-if-changed={deps}/{f}");
    }
}
