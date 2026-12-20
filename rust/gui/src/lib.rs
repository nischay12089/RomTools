use romtools_core::progress::{Progress, Silent};

slint::include_modules!();

/// Shared entry for desktop (main.rs) and Android (android_main).
pub fn run() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let weak = ui.as_weak();
    ui.on_ping_core(move || {
        // Proves romtools_core is linked on this platform.
        let ok = Silent.step("ping", 1, 1);
        if let Some(ui) = weak.upgrade() {
            ui.set_status(format!("romtools_core linked: Silent.step -> {ok}").into());
        }
    });
    ui.run()
}

/// Skia's prebuilt binary was built against a newer libc++ than any installed NDK (<= r29) ships, and needs
/// `std::__ndk1::__hash_memory(const void*, size_t)`. Every caller goes through this one out-of-line symbol,
/// so any deterministic hash is correct; FNV-1a here.
/// shortcut: drop this once the bundled NDK's libc++_shared.so exports __hash_memory (NDK r30+ presumably).
#[cfg(target_os = "android")]
#[unsafe(export_name = "_ZNSt6__ndk113__hash_memoryEPKvm")]
pub unsafe extern "C" fn ndk_hash_memory(ptr: *const u8, len: usize) -> usize {
    if len == 0 {
        return 0xcbf2_9ce4_8422_2325;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)) as usize
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    slint::android::init(app).expect("slint android init");
    run().expect("slint run");
}
