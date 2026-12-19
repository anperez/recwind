//! Puts the icon in the Windows executable, so Explorer and the taskbar show it. Nothing to do elsewhere.
//! Cross-compiling needs windres, which comes with mingw-w64.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/icon/recwind.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/icon/recwind.ico");
        res.compile().expect("could not add the icon to the Windows executable");
    }
}
