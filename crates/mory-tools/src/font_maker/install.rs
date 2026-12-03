//! "Install in Windows": the font goes where Windows puts fonts installed for
//! the current user (no administrator rights), is registered under HKCU and
//! loaded into the running session, so other apps see it without a restart.
//! On a Mac it is copied into `~/Library/Fonts`, which macOS watches: no
//! registration, apps see it as Font Book does.

use std::path::{Path, PathBuf};

use mory_core::{MoryError, MoryResult};

use super::{build_bytes, family_name, postscript_name, Format, Project};

#[cfg(windows)]
const FONTS_KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";

/// Folder of per-user fonts.
pub fn user_fonts_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Fonts"));
    }
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Fonts"))
}

/// The registry value Windows lists the font under.
pub fn registry_value(project: &Project) -> String {
    format!("{} Regular (TrueType)", family_name(project))
}

/// Installs the project's font for the current user and returns its family name.
pub fn install(project: &Project) -> MoryResult<String> {
    if !cfg!(any(windows, target_os = "macos")) {
        return Err(MoryError::Other("installing fonts is available on Windows and macOS only".into()));
    }
    let bytes = build_bytes(project, Format::Ttf)?;
    let dir =
        user_fonts_dir().ok_or_else(|| MoryError::Other("the user's fonts folder is unknown".into()))?;
    std::fs::create_dir_all(&dir)?;
    let value = registry_value(project);
    let previous = registered_path(&value);
    if let Some(old) = &previous {
        unload(old);
    }
    let stem = postscript_name(project);
    let path = write_free(&dir, &stem, &bytes)?;
    register(&value, &path)?;
    if let Some(old) = previous.filter(|old| *old != path) {
        // Freed by `unload` above unless another app still holds it.
        let _ = std::fs::remove_file(old);
    }
    load(&path)?;
    crate::editor::fonts::forget();
    Ok(family_name(project))
}

/// Writes `<stem>.ttf`, or `<stem>-2.ttf`… when the file is held by an app
/// that still uses the previous version.
fn write_free(dir: &Path, stem: &str, bytes: &[u8]) -> MoryResult<PathBuf> {
    let mut last = None;
    for n in 1..=50 {
        let name = if n == 1 { format!("{stem}.ttf") } else { format!("{stem}-{n}.ttf") };
        let path = dir.join(name);
        match std::fs::write(&path, bytes) {
            Ok(()) => return Ok(path),
            Err(e) => last = Some(e),
        }
    }
    Err(last.map(MoryError::from).unwrap_or_else(|| MoryError::Other("cannot write the font".into())))
}

#[cfg(windows)]
fn registered_path(value: &str) -> Option<PathBuf> {
    use winreg::enums::HKEY_CURRENT_USER;
    let key = winreg::RegKey::predef(HKEY_CURRENT_USER).open_subkey(FONTS_KEY).ok()?;
    let path: String = key.get_value(value).ok()?;
    Some(PathBuf::from(path))
}

#[cfg(windows)]
fn register(value: &str, path: &Path) -> MoryResult<()> {
    use winreg::enums::HKEY_CURRENT_USER;
    let (key, _) = winreg::RegKey::predef(HKEY_CURRENT_USER).create_subkey(FONTS_KEY)?;
    key.set_value(value, &path.to_string_lossy().into_owned())?;
    Ok(())
}

#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(windows)]
fn unload(path: &Path) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::RemoveFontResourceW;
    let w = wide(path);
    // Fails when it was not loaded; nothing to do then.
    unsafe {
        let _ = RemoveFontResourceW(PCWSTR(w.as_ptr()));
    }
}

#[cfg(windows)]
fn load(path: &Path) -> MoryResult<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::Graphics::Gdi::AddFontResourceW;
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, HWND_BROADCAST, WM_FONTCHANGE};
    let w = wide(path);
    let added = unsafe { AddFontResourceW(PCWSTR(w.as_ptr())) };
    if added == 0 {
        return Err(MoryError::Other("Windows did not accept the font".into()));
    }
    // Tells open apps the font list changed; they reload it when they want to.
    unsafe {
        let _ = PostMessageW(Some(HWND_BROADCAST), WM_FONTCHANGE, WPARAM(0), LPARAM(0));
    }
    Ok(())
}

#[cfg(not(windows))]
fn registered_path(_: &str) -> Option<PathBuf> {
    None
}

/// macOS needs no registration: the file in `~/Library/Fonts` is the install.
#[cfg(not(windows))]
fn register(_: &str, _: &Path) -> MoryResult<()> {
    Ok(())
}

#[cfg(not(windows))]
fn unload(_: &Path) {}

#[cfg(not(windows))]
fn load(_: &Path) -> MoryResult<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_free_file() {
        let p = Project { name: "Hand".into(), ..Project::default() };
        assert_eq!(registry_value(&p), "Hand Regular (TrueType)");
        let dir = tempfile::tempdir().unwrap();
        let a = write_free(dir.path(), "Hand-Regular", b"x").unwrap();
        assert_eq!(a.file_name().unwrap(), "Hand-Regular.ttf");
    }

    /// Windows accepts the built font (loaded into this process only, then removed;
    /// nothing is installed or registered).
    #[cfg(windows)]
    #[test]
    fn windows_loads_the_font() {
        use windows::core::PCWSTR;
        use windows::Win32::Graphics::Gdi::{AddFontResourceExW, RemoveFontResourceExW, FR_PRIVATE};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.ttf");
        std::fs::write(&path, build_bytes(&crate::font_maker::tests::sample_project(), Format::Ttf).unwrap())
            .unwrap();
        let w = wide(&path);
        let added = unsafe { AddFontResourceExW(PCWSTR(w.as_ptr()), FR_PRIVATE, None) };
        assert!(added > 0, "Windows rejected the font");
        unsafe {
            let _ = RemoveFontResourceExW(PCWSTR(w.as_ptr()), FR_PRIVATE.0, None);
        }
    }
}
