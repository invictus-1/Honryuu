fn main() {
    // DLLs come from Windows' own folder only, never from beside the exe.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    tauri_build::build()
}
