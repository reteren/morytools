//! The Explorer menu's `IExplorerCommand` (Phase 12, stage B;
//! docs/SHELL-INTEGRATION.md).
//!
//! It serves both menus:
//! - the classic one ("Show more options"): an `IContextMenu` handler
//!   (`context_menu`, 2.3.5, D-055), because a registry cascade keeps only
//!   16 entries in its whole tree;
//! - Windows 11's short menu, which only shows programs with a package
//!   identity: the package `src-tauri/shell-package/` (unsigned, with
//!   external location; D-052) registers the same class.
//!
//! It draws nothing of its own: it reads the menu tree `mory_shell::registry`
//! writes under `HKCU\Software\morytools\ExplorerMenu\.<ext>`, so Settings
//! (tools on and off, packs installed) reach both menus at once. A click
//! starts `morytools.exe` with the entry's arguments and *every* selected
//! file in one process.

// The exports are named in no .def file; the linker says so, harmlessly.
#![cfg_attr(windows, allow(linker_messages))]

pub mod command;

#[cfg(windows)]
mod com;
#[cfg(windows)]
mod context_menu;
#[cfg(windows)]
mod menu;

#[cfg(windows)]
pub use com::{DllCanUnloadNow, DllGetClassObject, CLSID};
#[cfg(windows)]
pub use context_menu::CLSID as MENU_HANDLER_CLSID;
