//! The Windows 11 Explorer menu, stage B (Phase 12, D-052): registers the
//! unsigned package with external location that brings `morytools_shell.dll`
//! (crates/mory-shell-ext) into Windows 11's short right-click menu.
//!
//! Windows installs an unsigned package with executable content for all
//! users only, so registering and removing it needs administrator rights:
//! `morytools.exe --register-win11-menu` / `--unregister-win11-menu` ask for
//! them (UAC) by starting themselves elevated, and the elevated copy runs
//! `Add-AppxPackage … -AllowUnsigned` / `Remove-AppxPackage`. Settings starts
//! these flags; the uninstaller starts the second.
//!
//! The package (`morytools-shell.msix`) and the DLL lie next to the exe; the
//! install folder is the package's external location. An update replaces
//! the DLL in place, the package stays registered.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

/// `Identity Name` in `src-tauri/shell-package/AppxManifest.xml`.
pub const PACKAGE: &str = "reteren.morytools.ExplorerMenu";
const MSIX: &str = "morytools-shell.msix";
const DLL: &str = "morytools_shell.dll";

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

fn install_dir() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(exe.parent().map(Path::to_path_buf).unwrap_or_default())
}

#[cfg(windows)]
fn windows_build() -> u32 {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
        .ok()
        .and_then(|b| b.parse().ok())
        .unwrap_or(0)
}

#[cfg(not(windows))]
fn windows_build() -> u32 {
    0
}

/// Runs a PowerShell script with no window; its exit code.
fn powershell(script: &str) -> std::io::Result<(i32, String)> {
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output()?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    Ok((out.status.code().unwrap_or(-1), text))
}

/// A path inside a single-quoted PowerShell string.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "''"))
}

/// Is the package registered (for this user; it is installed for all)?
fn registered() -> bool {
    mory_shell::registry::win11_package_registered()
}

pub fn status() -> Win11MenuStatus {
    let supported = cfg!(windows) && windows_build() >= 22000;
    let available = install_dir().map(|d| d.join(MSIX).is_file() && d.join(DLL).is_file()).unwrap_or(false);
    Win11MenuStatus { supported, available, installed: supported && registered() }
}

/// `--register-win11-menu` / `--unregister-win11-menu`: elevates itself
/// when it has to, then does the work. 0 on success.
pub fn run(register: bool) -> i32 {
    if !status().supported {
        tracing::warn!("the Windows 11 menu needs Windows 11");
        return if register { 2 } else { 0 };
    }
    // Nothing to remove: no prompt for administrator rights.
    if !register && !registered() {
        return 0;
    }
    if !elevated() {
        let flag = if register { "--register-win11-menu" } else { "--unregister-win11-menu" };
        return run_elevated(flag);
    }
    let result = if register { add() } else { remove() };
    match result {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("Windows 11 menu: {e}");
            1
        }
    }
}

fn add() -> Result<(), String> {
    let dir = install_dir().map_err(|e| e.to_string())?;
    let msix = dir.join(MSIX);
    if !msix.is_file() || !dir.join(DLL).is_file() {
        return Err(format!("{} or {DLL} is missing next to the exe", MSIX));
    }
    // A registered copy (an older version, another folder) goes first.
    let script = format!(
        "$ErrorActionPreference = 'Stop'; \
         Get-AppxPackage -AllUsers -Name '{PACKAGE}' | Remove-AppxPackage -AllUsers; \
         Add-AppxPackage -Path {} -ExternalLocation {} -AllowUnsigned",
        quoted(&msix),
        quoted(&dir)
    );
    match powershell(&script) {
        Ok((0, _)) => Ok(()),
        Ok((code, text)) => Err(format!("Add-AppxPackage failed ({code}): {}", text.trim())),
        Err(e) => Err(e.to_string()),
    }
}

fn remove() -> Result<(), String> {
    let script = format!(
        "$ErrorActionPreference = 'Stop'; Get-AppxPackage -AllUsers -Name '{PACKAGE}' | Remove-AppxPackage -AllUsers"
    );
    match powershell(&script) {
        Ok((0, _)) => Ok(()),
        Ok((code, text)) => Err(format!("Remove-AppxPackage failed ({code}): {}", text.trim())),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(windows)]
fn elevated() -> bool {
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

#[cfg(not(windows))]
fn elevated() -> bool {
    false
}

/// Starts this exe again with `flag`, elevated (the UAC prompt), and waits.
/// 1223 (ERROR_CANCELLED) when the prompt is refused.
#[cfg(windows)]
fn run_elevated(flag: &str) -> i32 {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let Ok(exe) = std::env::current_exe() else { return 1 };
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(flag);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_err() {
            let code = windows::Win32::Foundation::GetLastError().0 as i32;
            tracing::warn!("elevation refused or failed ({code})");
            return if code == 0 { 1 } else { code };
        }
        if info.hProcess.is_invalid() {
            return 1;
        }
        let mut code = 1u32;
        if WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0 {
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
        }
        let _ = CloseHandle(info.hProcess);
        code as i32
    }
}

#[cfg(not(windows))]
fn run_elevated(_flag: &str) -> i32 {
    1
}
