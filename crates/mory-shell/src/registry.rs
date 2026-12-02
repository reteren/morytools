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
//!
//! The same registration makes PSD, PSB and `.mtproj` files of this app
//! ([`FILE_TYPES`], D-097): its icon, opened in the Editor. Those do need
//! `SHChangeNotify`, or Explorer keeps drawing the old icons.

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

/// A file type of this app: its ProgID, the name Explorer shows for it and
/// the extensions it takes.
pub struct FileType {
    pub progid: &'static str,
    pub name: &'static str,
    pub extensions: &'static [&'static str],
}

/// The files morytools opens itself, in the Editor (D-097): PSD and PSB
/// (since 3.0.8) and its own projects (3.3.3).
pub const FILE_TYPES: [FileType; 2] = [
    FileType { progid: "morytools.psd", name: "Photoshop document", extensions: &[".psd", ".psb"] },
    FileType { progid: "morytools.project", name: "morytools project", extensions: &[".mtproj"] },
];

/// Their icon, the author's picture (3.3.3), put next to the exe by the installer.
pub const FILE_ICON: &str = r"icons\psd.ico";

/// Under `Software\Classes\.<ext>`: the ProgID that was the extension's
/// default before morytools took it, given back when morytools lets go.
pub const PREVIOUS_VALUE: &str = "morytools.previous";

#[cfg(windows)]
fn clsid_path() -> String {
    format!(r"Software\Classes\CLSID\{MENU_HANDLER_CLSID}")
}

#[cfg(windows)]
mod imp {
    use std::io;

    use mory_core::i18n::Texts;
    use mory_core::ToolId;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS};
    use winreg::RegKey;

    use super::{
        clsid_path, data_path, handler_path, verb_path, DATA_PATH, FILE_ICON, FILE_TYPES, MENU_HANDLER_CLSID,
        PREVIOUS_VALUE, SEPARATOR_BEFORE,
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
        let (classes, _) = hkcu.create_subkey(CLASSES)?;
        write_file_types(&classes, exe)?;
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

    /// The user's file classes, which win over the machine's.
    const CLASSES: &str = r"Software\Classes";

    /// The file types of this app (D-097): its icon (`icons\psd.ico` beside
    /// the exe, the app's icon when it is missing), opened in the Editor.
    /// Each extension is taken from whatever program had it; that program
    /// stays under "Open with" and gets the extension back on unregister. A
    /// choice made in Windows ("Open with › Always") still wins: Windows
    /// keeps it apart, and programs cannot write it.
    fn write_file_types(classes: &RegKey, exe: &str) -> io::Result<()> {
        let icon = std::path::Path::new(exe).with_file_name("").join(FILE_ICON);
        let icon = if icon.is_file() { format!("{},0", icon.display()) } else { format!("\"{exe}\",0") };
        for file_type in &FILE_TYPES {
            let (class, _) = classes.create_subkey(file_type.progid)?;
            class.set_value("", &file_type.name)?;
            let (default_icon, _) = class.create_subkey("DefaultIcon")?;
            default_icon.set_value("", &icon)?;
            let (command, _) = class.create_subkey(r"shell\open\command")?;
            command.set_value("", &format!("\"{exe}\" --tool editor -- \"%1\""))?;
            for ext in file_type.extensions {
                claim(classes, ext, file_type.progid)?;
            }
        }
        Ok(())
    }

    /// Makes `progid` the default of `ext`. The default it replaces is kept
    /// in [`PREVIOUS_VALUE`] and listed under "Open with". Returns whether
    /// the default changed.
    fn claim(classes: &RegKey, ext: &str, progid: &str) -> io::Result<bool> {
        let (key, _) = classes.create_subkey(ext)?;
        let (open_with, _) = key.create_subkey("OpenWithProgids")?;
        open_with.set_value(progid, &"")?;
        let current: String = key.get_value("").unwrap_or_default();
        if current == progid {
            return Ok(false);
        }
        if !current.is_empty() {
            key.set_value(PREVIOUS_VALUE, &current)?;
            open_with.set_value(&current, &"")?;
        }
        key.set_value("", &progid)?;
        Ok(true)
    }

    /// Gives `ext` back to the program [`claim`] took it from. A program that
    /// took it since keeps it. Keys left empty go, so `.mtproj` leaves no trace.
    fn release(classes: &RegKey, ext: &str, progid: &str) -> io::Result<()> {
        let Ok(key) = classes.open_subkey_with_flags(ext, KEY_ALL_ACCESS) else {
            return Ok(());
        };
        let current: String = key.get_value("").unwrap_or_default();
        let previous: String = key.get_value(PREVIOUS_VALUE).unwrap_or_default();
        if current == progid {
            if previous.is_empty() {
                key.delete_value("")?;
            } else {
                key.set_value("", &previous)?;
            }
        }
        let _ = key.delete_value(PREVIOUS_VALUE);
        if let Ok(open_with) = key.open_subkey_with_flags("OpenWithProgids", KEY_ALL_ACCESS) {
            let _ = open_with.delete_value(progid);
            if is_empty(&open_with) {
                drop(open_with);
                delete(&key, "OpenWithProgids")?;
            }
        }
        if is_empty(&key) {
            drop(key);
            delete(classes, ext)?;
        }
        Ok(())
    }

    fn is_empty(key: &RegKey) -> bool {
        key.query_info().map(|i| i.values == 0 && i.sub_keys == 0).unwrap_or(false)
    }

    fn remove_file_types(classes: &RegKey) -> io::Result<()> {
        for file_type in &FILE_TYPES {
            for ext in file_type.extensions {
                release(classes, ext, file_type.progid)?;
            }
            delete(classes, file_type.progid)?;
        }
        Ok(())
    }

    /// Takes the extensions back from a program that took them since they
    /// were registered (a Photoshop update writes `.psd` back to itself).
    /// Only the file types that are registered: the command and icon stay as
    /// the installer or Settings wrote them, so a dev build never points them
    /// at itself. Returns whether anything changed.
    fn reclaim(classes: &RegKey) -> io::Result<bool> {
        let mut changed = false;
        for file_type in &FILE_TYPES {
            if classes.open_subkey(file_type.progid).is_err() {
                continue;
            }
            for ext in file_type.extensions {
                changed |= claim(classes, ext, file_type.progid)?;
            }
        }
        Ok(changed)
    }

    /// [`reclaim`] for this user, at every start of the app (D-097).
    pub fn reclaim_file_types() -> io::Result<bool> {
        let (classes, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(CLASSES)?;
        reclaim(&classes)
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
        if let Ok(classes) = hkcu.open_subkey_with_flags(CLASSES, KEY_ALL_ACCESS) {
            remove_file_types(&classes)?;
        }
        let _ = delete(&RegKey::predef(HKEY_LOCAL_MACHINE), &clsid_path());
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use std::sync::atomic::{AtomicU32, Ordering};

        use super::*;

        const EXE: &str = r"C:\nowhere\morytools.exe";

        /// A `Classes` key of its own under HKCU, so the tests never touch the
        /// user's real file types. Removed on drop.
        struct Classes {
            root: String,
            key: RegKey,
        }

        impl Classes {
            fn new() -> Self {
                static NEXT: AtomicU32 = AtomicU32::new(0);
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                let root = format!(r"Software\morytools-test-{}-{n}", std::process::id());
                let (key, _) =
                    RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"{root}\Classes")).unwrap();
                Classes { root, key }
            }

            fn set_default(&self, ext: &str, progid: &str) {
                self.key.create_subkey(ext).unwrap().0.set_value("", &progid).unwrap();
            }

            fn value(&self, path: &str, name: &str) -> Option<String> {
                self.key.open_subkey(path).ok()?.get_value(name).ok()
            }

            fn open_with(&self, ext: &str) -> Vec<String> {
                self.key
                    .open_subkey(format!(r"{ext}\OpenWithProgids"))
                    .map(|k| k.enum_values().filter_map(Result::ok).map(|(name, _)| name).collect())
                    .unwrap_or_default()
            }
        }

        impl Drop for Classes {
            fn drop(&mut self) {
                let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.root);
            }
        }

        #[test]
        fn takes_psd_from_photoshop_and_gives_it_back() {
            let c = Classes::new();
            c.set_default(".psd", "Photoshop.Image.26");
            c.set_default(".psb", "Photoshop.PSBFile.190");
            write_file_types(&c.key, EXE).unwrap();
            assert_eq!(c.value(".psd", "").as_deref(), Some("morytools.psd"));
            assert_eq!(c.value(".psb", "").as_deref(), Some("morytools.psd"));
            assert_eq!(c.value(".psd", PREVIOUS_VALUE).as_deref(), Some("Photoshop.Image.26"));
            let mut open_with = c.open_with(".psd");
            open_with.sort();
            assert_eq!(open_with, ["Photoshop.Image.26", "morytools.psd"]);

            remove_file_types(&c.key).unwrap();
            assert_eq!(c.value(".psd", "").as_deref(), Some("Photoshop.Image.26"));
            assert_eq!(c.value(".psb", "").as_deref(), Some("Photoshop.PSBFile.190"));
            assert_eq!(c.value(".psd", PREVIOUS_VALUE), None);
            assert!(!c.open_with(".psd").contains(&"morytools.psd".to_string()));
            assert!(c.key.open_subkey("morytools.psd").is_err());
        }

        #[test]
        fn registering_again_keeps_the_program_it_took_from() {
            let c = Classes::new();
            c.set_default(".psd", "Photoshop.Image.26");
            write_file_types(&c.key, EXE).unwrap();
            write_file_types(&c.key, EXE).unwrap();
            assert_eq!(c.value(".psd", PREVIOUS_VALUE).as_deref(), Some("Photoshop.Image.26"));
            // `register` unregisters first, then writes.
            remove_file_types(&c.key).unwrap();
            write_file_types(&c.key, EXE).unwrap();
            assert_eq!(c.value(".psd", PREVIOUS_VALUE).as_deref(), Some("Photoshop.Image.26"));
        }

        #[test]
        fn a_project_opens_in_the_editor_and_leaves_no_trace() {
            let c = Classes::new();
            write_file_types(&c.key, EXE).unwrap();
            assert_eq!(c.value(".mtproj", "").as_deref(), Some("morytools.project"));
            assert_eq!(c.value("morytools.project", "").as_deref(), Some("morytools project"));
            assert_eq!(
                c.value(r"morytools.project\shell\open\command", "").as_deref(),
                Some(r#""C:\nowhere\morytools.exe" --tool editor -- "%1""#)
            );
            // No icons\psd.ico beside this exe: the app's own icon.
            assert_eq!(
                c.value(r"morytools.project\DefaultIcon", "").as_deref(),
                Some(r#""C:\nowhere\morytools.exe",0"#)
            );
            remove_file_types(&c.key).unwrap();
            assert!(c.key.open_subkey(".mtproj").is_err());
            assert!(c.key.open_subkey("morytools.project").is_err());
        }

        #[test]
        fn reclaims_what_another_program_took_since() {
            let c = Classes::new();
            c.set_default(".psd", "Photoshop.Image.26");
            write_file_types(&c.key, EXE).unwrap();
            c.set_default(".psd", "Photoshop.Image.27");
            assert!(reclaim(&c.key).unwrap());
            assert_eq!(c.value(".psd", "").as_deref(), Some("morytools.psd"));
            assert_eq!(c.value(".psd", PREVIOUS_VALUE).as_deref(), Some("Photoshop.Image.27"));
            assert!(!reclaim(&c.key).unwrap());
            remove_file_types(&c.key).unwrap();
            assert_eq!(c.value(".psd", "").as_deref(), Some("Photoshop.Image.27"));
        }

        #[test]
        fn reclaims_nothing_that_was_never_registered() {
            let c = Classes::new();
            c.set_default(".psd", "Photoshop.Image.26");
            assert!(!reclaim(&c.key).unwrap());
            assert_eq!(c.value(".psd", "").as_deref(), Some("Photoshop.Image.26"));
            assert!(c.key.open_subkey(".mtproj").is_err());
        }

        #[test]
        fn a_program_that_took_the_extension_keeps_it_on_unregister() {
            let c = Classes::new();
            write_file_types(&c.key, EXE).unwrap();
            c.set_default(".psd", "Photoshop.Image.27");
            remove_file_types(&c.key).unwrap();
            assert_eq!(c.value(".psd", "").as_deref(), Some("Photoshop.Image.27"));
        }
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
        Err(unsupported())
    }

    pub fn unregister() -> io::Result<()> {
        Err(unsupported())
    }

    pub fn win11_package_registered() -> bool {
        false
    }

    pub fn reclaim_file_types() -> io::Result<bool> {
        Err(unsupported())
    }

    fn unsupported() -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "Explorer menu is available on Windows only")
    }
}

pub use imp::{reclaim_file_types, register, unregister, win11_package_registered};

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
