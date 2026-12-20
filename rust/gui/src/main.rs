#![windows_subsystem = "windows"] // no console window behind the GUI on Windows

fn main() -> Result<(), slint::PlatformError> {
    romtools_gui::run()
}
