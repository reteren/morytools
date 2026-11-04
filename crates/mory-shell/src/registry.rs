//! Registry writer for the classic Explorer menu (Windows only).
//!
//! Everything lives under HKCU, so no administrator rights are needed and the
//! menu belongs to the user who enabled it:
//!
//! ```text
//! HKCU\Software\Classes\SystemFileAssociations\.png\shell\morytools
//!     MUIVerb          = "morytools"
//!     Icon             = "C:\...\morytools.exe",0
//!     SubCommands      = ""            (makes it a cascading submenu)
//!     MultiSelectModel = "Player"      (keeps the menu with >15 files selected)
//!     shell\02_crop-stretch
//!         MUIVerb      = "Crop & Stretch"
//!         SubCommands  = ""
//!         shell\01_half
//!             MUIVerb  = "1/2"
//!             command\(Default) = "C:\...\morytools.exe" --tool crop-stretch --action half --quick -- "%1"
//! ```
//!
//! Explorer re-reads these keys on every right-click, so no shell
//! notification is needed after writing them.

use crate::MenuItem;

/// Root of our verb under one extension.
pub fn verb_path(ext: &str) -> String {
    format!(r"Software\Classes\SystemFileAssociations\.{ext}\shell\morytools")
}

#[cfg(windows)]
mod imp {
    use std::io;

    use mory_core::ToolId;
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    use super::verb_path;
    use crate::{build_menu, command_line, ConvertTarget, MenuItem, MENU_KINDS};

    fn write_item(parent: &RegKey, item: &MenuItem, exe: &str) -> io::Result<()> {
        let (key, _) = parent.create_subkey(&item.key)?;
        key.set_value("MUIVerb", &item.label)?;
        if let Some(launch) = &item.launch {
            let (cmd, _) = key.create_subkey("command")?;
            cmd.set_value("", &command_line(exe, launch))?;
        } else {
            key.set_value("SubCommands", &"")?;
            let (shell, _) = key.create_subkey("shell")?;
            for child in &item.children {
                write_item(&shell, child, exe)?;
            }
        }
        Ok(())
    }

    /// Writes the menu for every supported extension. Existing entries are
    /// replaced, so this is also how the menu is refreshed after an update or
    /// a settings change. `ready(tool, ext)`: can the tool process that
    /// extension today; extensions with no ready tool get no menu at all.
    /// `targets(ext)`: what that extension converts into today.
    pub fn register(
        exe: &str,
        enabled: &[ToolId],
        ready: &dyn Fn(ToolId, &str) -> bool,
        targets: &dyn Fn(&str) -> Vec<ConvertTarget>,
    ) -> io::Result<()> {
        unregister()?;
        let win11 = win11_package_registered();
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for kind in MENU_KINDS {
            for ext in kind.extensions() {
                let items = build_menu(kind, enabled, &|tool| ready(tool, ext), &targets(ext));
                if items.is_empty() {
                    continue;
                }
                let (root, _) = hkcu.create_subkey(verb_path(ext))?;
                root.set_value("MUIVerb", &"morytools")?;
                root.set_value("Icon", &format!("\"{exe}\",0"))?;
                root.set_value("SubCommands", &"")?;
                root.set_value("MultiSelectModel", &"Player")?;
                // With the Windows 11 package registered its entry, which
                // reads this one, shows in both menus: this one stays as
                // its source but out of sight, or "Show more options" would
                // list morytools twice (D-052).
                if win11 {
                    root.set_value("LegacyDisable", &"")?;
                }
                let (shell, _) = root.create_subkey("shell")?;
                for item in &items {
                    write_item(&shell, item, exe)?;
                }
            }
        }
        Ok(())
    }

    /// Is the Windows 11 menu package (`reteren.morytools.ExplorerMenu`,
    /// src-tauri/src/win11_menu.rs) registered for this user? Read from the
    /// package repository in the registry: instant, unlike `Get-AppxPackage`.
    pub fn win11_package_registered() -> bool {
        const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(PACKAGES)
            .map(|k| {
                k.enum_keys()
                    .filter_map(Result::ok)
                    .any(|name| name.starts_with("reteren.morytools.ExplorerMenu_"))
            })
            .unwrap_or(false)
    }

    /// Removes every entry this app ever wrote. Missing keys are not errors.
    pub fn unregister() -> io::Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for kind in MENU_KINDS {
            for ext in kind.extensions() {
                match hkcu.delete_subkey_all(verb_path(ext)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io;

    use mory_core::ToolId;

    use crate::ConvertTarget;

    pub fn register(
        _exe: &str,
        _enabled: &[ToolId],
        _ready: &dyn Fn(ToolId, &str) -> bool,
        _targets: &dyn Fn(&str) -> Vec<ConvertTarget>,
    ) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "Explorer menu is Windows-only"))
    }

    pub fn unregister() -> io::Result<()> {
        Ok(())
    }

    pub fn win11_package_registered() -> bool {
        false
    }
}

pub use imp::{register, unregister, win11_package_registered};

/// Human-readable dump of what [`register`] would write, for the CLI and logs.
pub fn describe(items: &[MenuItem], exe: &str) -> String {
    fn walk(out: &mut String, items: &[MenuItem], exe: &str, depth: usize) {
        for i in items {
            let pad = "  ".repeat(depth);
            match &i.launch {
                Some(l) => out.push_str(&format!(
                    "{pad}{} [{}]\n{pad}    {}\n",
                    i.label.replace("&&", "&"),
                    i.key,
                    crate::command_line(exe, l)
                )),
                None => {
                    out.push_str(&format!("{pad}{} ▸ [{}]\n", i.label.replace("&&", "&"), i.key));
                    walk(out, &i.children, exe, depth + 1);
                }
            }
        }
    }
    let mut out = String::new();
    walk(&mut out, items, exe, 0);
    out
}
