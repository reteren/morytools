//! morytools-setup (D-091): the installer as a window in the app's own style.
//! It carries the NSIS setup that Tauri builds and runs it silently behind a
//! page drawn with the app's own Foundry stylesheets. `tools/build-installer.mjs`
//! builds it; see `crates/mory-setup/build.rs` for what it packs.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod args;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() {
    window::run();
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("morytools-setup runs on Windows only");
    std::process::ExitCode::FAILURE
}
