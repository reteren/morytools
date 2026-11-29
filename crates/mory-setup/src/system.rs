//! What the installer window needs to know about this computer: where
//! morytools is installed (the NSIS installer's own registry keys, Tauri's
//! template), whether it is running there, and where the desktop is.

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

/// `MANUPRODUCTKEY`: its default value is the install folder.
const PRODUCT_KEY: &str = r"Software\reteren\morytools";
/// `UNINSTKEY`: `DisplayVersion` is the installed version.
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\morytools";
/// The program the installer puts in the folder.
pub const MAIN_EXE: &str = "morytools.exe";

/// A string value under HKEY_CURRENT_USER (the app installs per user).
fn reg_string(key: &str, value: Option<&str>) -> Option<String> {
    let key = HSTRING::from(key);
    let name = value.map(HSTRING::from);
    let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
    let mut size = 0u32;
    // SAFETY: plain Win32 calls with buffers that outlive them; the size is in bytes.
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &key, name, RRF_RT_REG_SZ, None, None, Some(&mut size)).ok().ok()?;
        let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
        let mut bytes = (buf.len() * 2) as u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// The folder and version of the morytools installed now, if any.
pub fn installed() -> Option<(PathBuf, String)> {
    let dir = reg_string(PRODUCT_KEY, None)?;
    let dir = PathBuf::from(dir.trim().trim_matches('"'));
    let version = reg_string(UNINSTALL_KEY, Some("DisplayVersion")).unwrap_or_default();
    Some((dir, version))
}

/// Where a fresh install goes: the NSIS installer's own default for a
/// per-user install, `%LOCALAPPDATA%\morytools`.
pub fn default_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("morytools")
}

/// The user's desktop folder (it may live in OneDrive).
pub fn desktop() -> Option<PathBuf> {
    // SAFETY: the returned string is freed with CoTaskMemFree, as the API asks.
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as *const _));
        path
    }
}

/// Whether a morytools.exe from `dir` is running: the silent installer would
/// close it without asking (Restart Manager), so the window warns first.
pub fn running_in(dir: &Path) -> bool {
    let target = dir.join(MAIN_EXE).to_string_lossy().to_lowercase();
    // SAFETY: a process snapshot walked with a correctly sized entry; every
    // handle opened here is closed here.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut more = Process32FirstW(snap, &mut entry).is_ok();
        while more && !found {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case(MAIN_EXE) {
                if let Ok(process) =
                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, entry.th32ProcessID)
                {
                    let mut buf = [0u16; 1024];
                    let mut size = buf.len() as u32;
                    if QueryFullProcessImageNameW(
                        process,
                        PROCESS_NAME_WIN32,
                        PWSTR(buf.as_mut_ptr()),
                        &mut size,
                    )
                    .is_ok()
                    {
                        found = String::from_utf16_lossy(&buf[..size as usize]).to_lowercase() == target;
                    }
                    let _ = CloseHandle(process);
                }
            }
            more = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// Waits until the process ends, at most `limit`. Gone already counts as ended.
pub fn wait_for_exit(pid: u32, limit: Duration) {
    // SAFETY: the handle opened here is closed here.
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(process, limit.as_millis().min(u32::MAX as u128 - 1) as u32);
            let _ = CloseHandle(process);
        }
    }
}

/// -1, 0 or 1 as `a` is older, the same as or newer than `b` ("3.2.4").
pub fn compare_versions(a: &str, b: &str) -> i32 {
    let parts =
        |v: &str| v.split(['.', '-', '+']).map(|p| p.parse::<u64>().unwrap_or(0)).take(3).collect::<Vec<_>>();
    let (a, b) = (parts(a), parts(b));
    for i in 0..3 {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return if x < y { -1 } else { 1 };
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_ends_with_the_process_or_the_limit() {
        use std::process::Command;
        use std::time::Instant;
        let mut child = Command::new("cmd").args(["/C", "ping -n 2 127.0.0.1 >nul"]).spawn().unwrap();
        wait_for_exit(child.id(), Duration::from_secs(30));
        assert!(child.try_wait().unwrap().is_some(), "returned before the process ended");

        let start = Instant::now();
        wait_for_exit(std::process::id(), Duration::from_millis(150));
        assert!(start.elapsed() >= Duration::from_millis(140), "our own process is still here");
        assert!(start.elapsed() < Duration::from_secs(5));

        // Not a process: at once.
        wait_for_exit(u32::MAX - 3, Duration::from_secs(30));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(compare_versions("3.2.4", "3.2.5"), -1);
        assert_eq!(compare_versions("3.10.0", "3.9.9"), 1);
        assert_eq!(compare_versions("3.2.4", "3.2.4"), 0);
        assert_eq!(compare_versions("", "0.0.1"), -1);
    }
}
