//! Registry writer for the classic Explorer menu (Windows only).
//!
//! Everything the menu needs lives under HKCU, so no administrator rights
//! are needed and the menu belongs to the user who enabled it. The menu
//! itself is data, one tree per extension, shown by `morytools_shell.dll`
//! (crates/mory-shell-ext) as an `IContextMenu` handler, because a registry
//! cascade keeps only 16 entries in its whole tree (2.3.5, D-055):
//!
//! ```text
//! HKCU\Software\morytools\ExplorerMenu\.png           (the data)
//!     MUIVerb          = "morytools"
//!     Icon             = "C:\...\morytools.exe",0
//!     shell\03_converter
//!         MUIVerb      = "Convert to"
//!         shell\13_pdf
//!             MUIVerb      = "PDF"
//!             CommandFlags = 0x20   (a line above: a new group)
//!             command\(Default) = "C:\...\morytools.exe" --tool converter --action to:pdf --quick -- "%1"
//! HKCU\Software\Classes\SystemFileAssociations\.png\shellex\ContextMenuHandlers\morytools
//!     (Default)      = "{7b3f9e2a-…}"
//! HKCU\Software\Classes\CLSID\{7b3f9e2a-…}\InprocServer32   (and HKLM, when elevated)
//!     (Default)      = "C:\...\morytools_shell.dll"
//!     ThreadingModel = "Apartment"
//! ```
//!
//! An elevated Explorer (UAC off) loads no handler registered under HKCU
//! only, so an elevated process (the installer) also registers the class
//! under HKLM. With the Windows 11 package registered, its entry shows in
//! both menus, so no handler is written (D-052). Without the DLL (a dev
//! build) the menu is the old static cascade under
//! `SystemFileAssociations\.png\shell\morytools`, cut by Windows at 16
//! entries. Explorer re-reads these keys on every right-click, so no shell
//! notification is needed after writing them.

use crate::MenuItem;

/// Root of the static verb under one extension (no DLL).
pub fn verb_path(ext: &str) -> String {
    format!(r"Software\Classes\SystemFileAssociations\.{ext}\shell\morytools")
}

/// The context menu handler under one extension.
pub fn handler_path(ext: &str) -> String {
    format!(r"Software\Classes\SystemFileAssociations\.{ext}\shellex\ContextMenuHandlers\morytools")
}

/// Where the menu trees live, one key per extension (`.png`).
pub const DATA_PATH: &str = r"Software\morytools\ExplorerMenu";

/// The menu tree for one extension.
pub fn data_path(ext: &str) -> String {
    format!(r"{DATA_PATH}\.{ext}")
}

/// The classic menu's handler in `morytools_shell.dll`
/// (`mory_shell_ext::MENU_HANDLER_CLSID`).
pub const MENU_HANDLER_CLSID: &str = "{7b3f9e2a-5c41-4d8e-9a6f-2e1c0b8d4f63}";

/// The DLL's file name, next to `morytools.exe`.
pub const HANDLER_DLL: &str = "morytools_shell.dll";

/// `ECF_SEPARATORBEFORE`, as static verbs and the DLL read it.
pub const SEPARATOR_BEFORE: u32 = 0x20;

/// The file type PSD and PSB files get (3.0.8, author: "an icon for psd and
/// psb in the look of our program; I will replace the icon later").
pub const PSD_PROGID: &str = "morytools.psd";
/// Extensions that get it.
pub const PSD_EXTENSIONS: [&str; 2] = [".psd", ".psb"];
/// Where the installer puts its icon, next to the exe.
pub const PSD_ICON: &str = r"icons\psd.ico";

fn clsid_path() -> String {
    format!(r"Software\Classes\CLSID\{MENU_HANDLER_CLSID}")
}

#[cfg(windows)]
mod imp {
    use std::io;

    use mory_core::i18n::Texts;
    use mory_core::ToolId;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    use super::{
        clsid_path, data_path, handler_path, verb_path, DATA_PATH, MENU_HANDLER_CLSID, PSD_EXTENSIONS,
        PSD_ICON, PSD_PROGID, SEPARATOR_BEFORE,
    };
    use crate::{build_menu, command_line, ConvertTarget, MenuItem, MENU_KINDS};

    fn write_item(parent: &RegKey, item: &MenuItem, exe: &str) -> io::Result<()> {
        let (key, _) = parent.create_subkey(&item.key)?;
        key.set_value("MUIVerb", &item.label)?;
        if item.separator_before {
            key.set_value("CommandFlags", &SEPARATOR_BEFORE)?;
        }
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

    fn register_class(root: &RegKey, dll: &str) -> io::Result<()> {
        let (class, _) = root.create_subkey(clsid_path())?;
        class.set_value("", &"morytools Explorer menu")?;
        let (server, _) = class.create_subkey("InprocServer32")?;
        server.set_value("", &dll)?;
        server.set_value("ThreadingModel", &"Apartment")
    }

    fn delete(root: &RegKey, path: &str) -> io::Result<()> {
        match root.delete_subkey_all(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Writes the menu for every supported extension. Existing entries are
    /// replaced, so this is also how the menu is refreshed after an update or
    /// a settings change. `ready(tool, ext)`: can the tool process that
    /// extension today; extensions with no ready tool get no menu at all.
    /// `targets(ext)`: what that extension converts into today. `dll`:
    /// `morytools_shell.dll`, which shows the whole menu; without it the
    /// menu is a static cascade, cut by Windows at 16 entries. `texts`: the
    /// UI language the labels are written in.
    pub fn register(
        exe: &str,
        dll: Option<&str>,
        enabled: &[ToolId],
        ready: &dyn Fn(ToolId, &str) -> bool,
        targets: &dyn Fn(&str) -> Vec<ConvertTarget>,
        texts: &Texts,
    ) -> io::Result<()> {
        unregister()?;
        let win11 = win11_package_registered();
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        register_file_types(&hkcu, exe)?;
        let icon = format!("\"{exe}\",0");
        if let Some(dll) = dll {
            register_class(&hkcu, dll)?;
            // Only an elevated process may; an elevated Explorer needs it.
            let _ = register_class(&RegKey::predef(HKEY_LOCAL_MACHINE), dll);
        }
        for kind in MENU_KINDS {
            for ext in kind.extensions() {
                let items = build_menu(kind, enabled, &|tool| ready(tool, ext), &targets(ext), texts);
                if items.is_empty() {
                    continue;
                }
                let (data, _) = hkcu.create_subkey(data_path(ext))?;
                data.set_value("MUIVerb", &"morytools")?;
                data.set_value("Icon", &icon)?;
                let (shell, _) = data.create_subkey("shell")?;
                for item in &items {
                    write_item(&shell, item, exe)?;
                }

                if dll.is_some() {
                    // The Windows 11 package's entry shows in both menus.
                    if !win11 {
                        let (handler, _) = hkcu.create_subkey(handler_path(ext))?;
                        handler.set_value("", &MENU_HANDLER_CLSID)?;
                    }
                    continue;
                }
                let (root, _) = hkcu.create_subkey(verb_path(ext))?;
                root.set_value("MUIVerb", &"morytools")?;
                root.set_value("Icon", &icon)?;
                root.set_value("MultiSelectModel", &"Player")?;
                if win11 {
                    root.set_value("LegacyDisable", &"")?;
                }
                root.set_value("SubCommands", &"")?;
                let (shell, _) = root.create_subkey("shell")?;
                for item in &items {
                    write_item(&shell, item, exe)?;
                }
            }
        }
        Ok(())
    }

    /// PSD and PSB as a file type of this app: its own icon (`icons\psd.ico`
    /// beside the exe, the app's icon when it is missing), opened in the
    /// Editor, listed under "Open with". It becomes the extension's default
    /// only when nothing else is set for this user; a choice made in Windows
    /// ("Open with › Always") still wins, as Windows keeps it apart.
    fn register_file_types(hkcu: &RegKey, exe: &str) -> io::Result<()> {
        let icon = std::path::Path::new(exe).with_file_name("").join(PSD_ICON);
        let icon = if icon.is_file() { format!("{},0", icon.display()) } else { format!("\"{exe}\",0") };
        let (class, _) = hkcu.create_subkey(format!(r"Software\Classes\{PSD_PROGID}"))?;
        class.set_value("", &"Photoshop document")?;
        let (default_icon, _) = class.create_subkey("DefaultIcon")?;
        default_icon.set_value("", &icon)?;
        let (command, _) = class.create_subkey(r"shell\open\command")?;
        command.set_value("", &format!("\"{exe}\" --tool editor -- \"%1\""))?;
        for ext in PSD_EXTENSIONS {
            let (key, _) = hkcu.create_subkey(format!(r"Software\Classes\{ext}"))?;
            let current: String = key.get_value("").unwrap_or_default();
            if current.is_empty() || current == PSD_PROGID {
                key.set_value("", &PSD_PROGID)?;
            }
            let (open_with, _) = key.create_subkey("OpenWithProgids")?;
            open_with.set_value(PSD_PROGID, &"")?;
        }
        Ok(())
    }

    fn unregister_file_types(hkcu: &RegKey) -> io::Result<()> {
        for ext in PSD_EXTENSIONS {
            if let Ok(key) =
                hkcu.open_subkey_with_flags(format!(r"Software\Classes\{ext}"), winreg::enums::KEY_ALL_ACCESS)
            {
                let current: String = key.get_value("").unwrap_or_default();
                if current == PSD_PROGID {
                    let _ = key.delete_value("");
                }
                if let Ok(open_with) =
                    key.open_subkey_with_flags("OpenWithProgids", winreg::enums::KEY_ALL_ACCESS)
                {
                    let _ = open_with.delete_value(PSD_PROGID);
                }
            }
        }
        delete(hkcu, &format!(r"Software\Classes\{PSD_PROGID}"))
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

    /// Removes every entry this app ever wrote. Missing keys are not errors;
    /// the machine-wide class goes only when this process may remove it.
    pub fn unregister() -> io::Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for kind in MENU_KINDS {
            for ext in kind.extensions() {
                delete(&hkcu, &verb_path(ext))?;
                delete(&hkcu, &handler_path(ext))?;
            }
        }
        delete(&hkcu, DATA_PATH)?;
        delete(&hkcu, &clsid_path())?;
        unregister_file_types(&hkcu)?;
        let _ = delete(&RegKey::predef(HKEY_LOCAL_MACHINE), &clsid_path());
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io;

    use mory_core::i18n::Texts;
    use mory_core::ToolId;

    use crate::ConvertTarget;

    pub fn register(
        _exe: &str,
        _dll: Option<&str>,
        _enabled: &[ToolId],
        _ready: &dyn Fn(ToolId, &str) -> bool,
        _targets: &dyn Fn(&str) -> Vec<ConvertTarget>,
        _texts: &Texts,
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
            if i.separator_before {
                out.push_str(&format!("{pad}────\n"));
            }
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
