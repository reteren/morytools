//! Where morytools keeps its own files, per platform. The app, the CLI and the
//! MCP server all read these, so a pack installed by one is seen by the others.
//!
//! | | Windows | macOS | Linux |
//! |---|---|---|---|
//! | config | `%APPDATA%\morytools` | `~/Library/Application Support/morytools` | `$XDG_CONFIG_HOME/morytools` |
//! | local | `%LOCALAPPDATA%\morytools` | `~/Library/Application Support/morytools` | `$XDG_DATA_HOME/morytools` |
//! | logs | `%APPDATA%\morytools\logs` | `~/Library/Logs/morytools` | `<config>/logs` |
//!
//! Without the variable a platform needs, everything falls back to the temp folder.

use std::path::PathBuf;

const APP: &str = "morytools";

/// Settings and other small files that may follow the user (Roaming on Windows).
pub fn config_dir() -> PathBuf {
    config_base().unwrap_or_else(std::env::temp_dir).join(APP)
}

/// Big files that stay on this machine: packs, models.
pub fn local_dir() -> PathBuf {
    local_base().unwrap_or_else(std::env::temp_dir).join(APP)
}

/// FFmpeg, models and the other downloaded packs.
pub fn packs_dir() -> PathBuf {
    local_dir().join("packs")
}

/// Daily logs.
pub fn logs_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        if let Some(home) = home() {
            return home.join("Library").join("Logs").join(APP);
        }
    }
    config_dir().join("logs")
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home() -> Option<PathBuf> {
    var("HOME")
}

fn config_base() -> Option<PathBuf> {
    if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library").join("Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| home().map(|h| h.join(".config")))
    }
}

fn local_base() -> Option<PathBuf> {
    if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library").join("Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| home().map(|h| h.join(".local").join("share")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_is_named_for_the_app() {
        for dir in [config_dir(), local_dir()] {
            assert!(dir.ends_with(APP), "{}", dir.display());
        }
        assert!(packs_dir().starts_with(local_dir()));
        assert!(logs_dir().components().any(|c| c.as_os_str() == APP));
    }

    #[cfg(windows)]
    #[test]
    fn windows_folders_are_unchanged() {
        if let (Some(roaming), Some(local)) = (var("APPDATA"), var("LOCALAPPDATA")) {
            assert_eq!(config_dir(), roaming.join(APP));
            assert_eq!(packs_dir(), local.join(APP).join("packs"));
            assert_eq!(logs_dir(), roaming.join(APP).join("logs"));
        }
    }
}
