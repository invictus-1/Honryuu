use std::fs;
use std::path::Path;

/// The setup shows the same river as the app, so its page is put together from both.
fn main() {
    let (app, own, page) = (Path::new("../app/ui"), Path::new("ui"), Path::new("page"));
    let _ = fs::remove_dir_all(page);
    fs::create_dir_all(page.join("fonts")).unwrap();
    for f in ["app.css", "themes.css", "waters.js", "scene.js"] {
        fs::copy(app.join(f), page.join(f)).unwrap();
        println!("cargo:rerun-if-changed=../app/ui/{f}");
    }
    // "fonts" here has the Japanese one with only the few characters the setup writes: 3 MB less.
    for (from, to) in [(app.join("fonts"), page.join("fonts")), ("fonts".into(), page.join("fonts")), (own.into(), page.into())] {
        for f in fs::read_dir(&from).unwrap().flatten().filter(|f| f.path().is_file()) {
            fs::copy(f.path(), to.join(f.file_name())).unwrap();
        }
        println!("cargo:rerun-if-changed={}", from.display());
    }
    // DLLs come from Windows' own folder only: anything can lie beside a setup in "Downloads".
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    tauri_build::build()
}
