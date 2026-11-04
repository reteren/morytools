//! The Windows 11 Explorer menu (Phase 12, stage B; docs/SHELL-INTEGRATION.md).
//!
//! Windows 11's short right-click menu only shows entries of programs with a
//! package identity, through a COM object implementing `IExplorerCommand`.
//! This DLL is that object. It draws nothing of its own: it reads the
//! classic menu that `mory_shell::registry` already writes under
//! `HKCU\Software\Classes\SystemFileAssociations\.<ext>\shell\morytools` and
//! shows the same entries, so Settings (tools on and off, packs installed)
//! reach both menus at once. A click starts `morytools.exe` with the entry's
//! arguments and *every* selected file in one process (the classic menu
//! starts one process per file).
//!
//! The package that registers it: `src-tauri/shell-package/` (unsigned,
//! with external location; D-052).

// The exports are named in no .def file; the linker says so, harmlessly.
#![allow(linker_messages)]

pub mod command;

#[cfg(windows)]
mod com;
#[cfg(windows)]
mod menu;

#[cfg(windows)]
pub use com::{DllCanUnloadNow, DllGetClassObject, CLSID};
