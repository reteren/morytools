//! The classic menu's registry keys as a tree (see `mory_shell::registry`).

use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
use winreg::RegKey;

use crate::command;

#[derive(Debug, Clone)]
pub struct Node {
    pub label: String,
    /// The classic command line; `None` for a submenu.
    pub command: Option<String>,
    pub children: Vec<Node>,
}

fn verb_path(ext: &str) -> String {
    format!(r"Software\Classes\SystemFileAssociations\.{ext}\shell\morytools")
}

/// The `morytools ▸` entries for files with extension `ext` (lower case,
/// no dot), and the root's icon; empty when the classic menu has none.
pub fn for_extension(ext: &str) -> (Vec<Node>, Option<String>) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(root) = hkcu.open_subkey_with_flags(verb_path(ext), KEY_READ) else {
        return (Vec::new(), None);
    };
    let icon = root.get_value::<String, _>("Icon").ok().map(|v| command::icon(&v));
    let nodes =
        root.open_subkey_with_flags("shell", KEY_READ).map(|shell| children(&shell)).unwrap_or_default();
    (nodes, icon)
}

/// Sub-keys in name order: the classic menu orders its entries by key name.
fn children(shell: &RegKey) -> Vec<Node> {
    let mut names: Vec<String> = shell.enum_keys().filter_map(Result::ok).collect();
    names.sort();
    names
        .iter()
        .filter_map(|name| {
            let key = shell.open_subkey_with_flags(name, KEY_READ).ok()?;
            let label =
                command::label(&key.get_value::<String, _>("MUIVerb").unwrap_or_else(|_| name.clone()));
            let command = key
                .open_subkey_with_flags("command", KEY_READ)
                .ok()
                .and_then(|c| c.get_value::<String, _>("").ok());
            let children =
                key.open_subkey_with_flags("shell", KEY_READ).map(|s| children(&s)).unwrap_or_default();
            if command.is_none() && children.is_empty() {
                return None;
            }
            Some(Node { label, command, children })
        })
        .collect()
}
