//! Availability of the Windows 11 Explorer menu.

use serde::Serialize;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{run, status};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Win11MenuStatus {
    /// Windows 11 (build 22000+): the only place the short menu and
    /// unsigned packages exist.
    pub supported: bool,
    /// The package and the DLL were installed with the app (not in a dev build).
    pub available: bool,
    /// The package is registered.
    pub installed: bool,
}

#[cfg(not(windows))]
pub fn status() -> Win11MenuStatus {
    Win11MenuStatus { supported: false, available: false, installed: false }
}
