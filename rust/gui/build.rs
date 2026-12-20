fn main() {
    slint_build::compile("ui/app.slint").expect("compile ui/app.slint");
    // Skia (Slint's Android renderer) needs the NDK C++ runtime; cargo-apk bundles libc++_shared.so once it is NEEDED.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-lib=c++_shared");
    }
}
