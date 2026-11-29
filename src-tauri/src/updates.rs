//! Updates (docs/UPDATES.md, D-100): asks the published `latest.json` whether
//! there is a newer morytools, downloads its installer and starts it.
//!
//! The updater plugin does the two parts that must not be home-made: reading
//! the manifest and checking the author's signature on the downloaded bytes.
//! Its own `install` is not used: it ends the process on the spot (no
//! clean-up of the staging folder) and runs a bare NSIS setup. The payload
//! here is the styled installer (crates/mory-setup) in its update mode.
//!
//! Nothing here takes a path or an address from the page.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use mory_core::{MoryError, MoryResult};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::commands::JobProgress;
use crate::{events, AppState};

/// The check is one small file; past this the address counts as unreachable.
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// A download that stands still this long is given up.
const STALL_TIMEOUT: Duration = Duration::from_secs(45);
/// How often a running download looks at its Cancel.
const CANCEL_EVERY: Duration = Duration::from_millis(100);

/// Debug builds only: another manifest and another folder to install into,
/// so a test never touches the published address or a real install.
#[cfg(debug_assertions)]
const TEST_URL: &str = "MORYTOOLS_UPDATE_URL";
#[cfg(debug_assertions)]
const TEST_DIR: &str = "MORYTOOLS_UPDATE_DIR";

/// What the last check and the last download left, for the next step.
#[derive(Default)]
pub struct Updates {
    found: Mutex<Option<Update>>,
    /// What is downloaded, and the file it is in.
    ready: Mutex<Option<(Update, PathBuf)>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    /// The release notes, plain text.
    pub notes: Option<String>,
    /// Bytes to download, when the manifest says so.
    pub size: Option<u64>,
    /// This copy was put here by the installer, so it can be updated in place.
    pub installed: bool,
}

/// The newer version, or `None` when this one is the newest.
#[tauri::command]
pub async fn update_check(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<UpdateInfo>, MoryError> {
    online(&state)?;
    let builder = app.updater_builder().timeout(CHECK_TIMEOUT).configure_client(|client| {
        let client = client.connect_timeout(CONNECT_TIMEOUT).read_timeout(STALL_TIMEOUT);
        client.https_only(!cfg!(debug_assertions))
    });
    #[cfg(debug_assertions)]
    let builder = match std::env::var(TEST_URL).ok().and_then(|u| tauri::Url::parse(&u).ok()) {
        Some(url) => builder.endpoints(vec![url]).map_err(check_error)?,
        None => builder,
    };
    let found = builder.build().map_err(check_error)?.check().await.map_err(check_error)?;
    let info = found.as_ref().map(|u| UpdateInfo {
        version: u.version.clone(),
        current: u.current_version.clone(),
        notes: u.body.clone().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
        size: manifest_size(&u.raw_json),
        installed: install_dir().is_ok(),
    });
    *lock(&state.updates.found) = found;
    Ok(info)
}

/// Downloads the version the last check found and verifies its signature.
#[tauri::command]
pub async fn update_download(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<(), MoryError> {
    online(&state)?;
    install_dir()?;
    // Said before the download, not after it.
    idle(&state)?;
    let update = lock(&state.updates.found)
        .clone()
        .ok_or_else(|| MoryError::UpdateServer("nothing was found to download".into()))?;
    if lock(&state.updates.ready).as_ref().is_some_and(|(u, p)| u.version == update.version && p.exists()) {
        return Ok(());
    }

    let token = state.start_job(&job_id);
    let known = manifest_size(&update.raw_json);
    let mut got = 0u64;
    let progress = |bytes: usize, total: Option<u64>| {
        got += bytes as u64;
        let fraction = fraction(got, total.or(known));
        let _ = app.emit(events::JOB_PROGRESS, JobProgress { job_id: job_id.clone(), fraction });
    };
    let cancelled = async {
        while !token.is_cancelled() {
            tokio::time::sleep(CANCEL_EVERY).await;
        }
    };
    // Dropping the download closes its connection.
    let result = tokio::select! {
        r = update.download(progress, || {}) => r.map_err(download_error),
        () = cancelled => Err(MoryError::Cancelled),
    };
    state.finish_job(&job_id);
    let bytes = result?;

    let path = download_dir().join(setup_name(&update.version));
    fs::create_dir_all(download_dir())?;
    fs::write(&path, &bytes)?;
    tracing::info!("update {} downloaded and verified ({} bytes)", update.version, bytes.len());
    *lock(&state.updates.ready) = Some((update, path));
    Ok(())
}

/// Starts the downloaded installer and closes the app. The frontend has asked
/// about unsaved work by now.
#[tauri::command]
pub fn update_apply(app: AppHandle, state: State<'_, AppState>) -> Result<(), MoryError> {
    idle(&state)?;
    let dir = install_dir()?;
    let (update, setup) = lock(&state.updates.ready)
        .clone()
        .ok_or_else(|| MoryError::UpdateServer("nothing is downloaded".into()))?;
    // It has lain in the temp folder since: it must still be the signed file.
    if let Err(e) =
        fs::read(&setup).map_err(MoryError::from).and_then(|b| update.verify(&b).map_err(download_error))
    {
        *lock(&state.updates.ready) = None;
        return Err(e);
    }
    // "system" resolved here: the installer's WebView2 may name another language
    // than Windows does (crate::system_language).
    let language = mory_core::i18n::resolve(
        &state.settings().general.language,
        &crate::system_language::system_ui_languages(),
    );
    std::process::Command::new(&setup)
        .args(setup_args(&dir, std::process::id(), language))
        .current_dir(download_dir())
        .spawn()?;
    tracing::info!("update {}: the installer is running, closing", update.version);
    app.exit(0);
    Ok(())
}

/// Takes away the installer of the update that started this version.
pub fn remove_leftovers() {
    let dir = download_dir();
    if dir.exists() {
        // The installer that just opened this window may still hold its file:
        // the next start gets it.
        if let Err(e) = fs::remove_dir_all(&dir) {
            tracing::info!("update folder not removed yet: {e}");
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn online(state: &AppState) -> MoryResult<()> {
    if state.settings().privacy.allow_network {
        Ok(())
    } else {
        Err(MoryError::NetworkOff)
    }
}

/// The update closes the program: not while a tool or a quick action works.
fn idle(state: &AppState) -> MoryResult<()> {
    if lock(&state.jobs).is_empty() && !crate::quick::busy() {
        Ok(())
    } else {
        Err(MoryError::UpdateBusy)
    }
}

fn download_dir() -> PathBuf {
    std::env::temp_dir().join("morytools-update")
}

fn setup_name(version: &str) -> String {
    format!("morytools_{version}_x64-setup.exe")
}

/// The folder the update goes into: where this program runs from, when the
/// installer put it there.
fn install_dir() -> MoryResult<PathBuf> {
    #[cfg(debug_assertions)]
    let dir = std::env::var_os(TEST_DIR).map(PathBuf::from).ok_or(MoryError::UpdateNotInstalled)?;
    #[cfg(not(debug_assertions))]
    let dir = std::env::current_exe()?.parent().map(Path::to_path_buf).unwrap_or_default();
    installed_in(&dir)
}

/// NSIS leaves its uninstaller beside the program.
fn installed_in(dir: &Path) -> MoryResult<PathBuf> {
    if dir.join("uninstall.exe").is_file() {
        Ok(dir.to_path_buf())
    } else {
        Err(MoryError::UpdateNotInstalled)
    }
}

/// crates/mory-setup/src/args.rs reads them.
fn setup_args(dir: &Path, pid: u32, language: &str) -> Vec<OsString> {
    vec![
        "--update".into(),
        "--dir".into(),
        dir.into(),
        "--wait".into(),
        pid.to_string().into(),
        "--lang".into(),
        language.into(),
    ]
}

/// `size` in `latest.json`, beside the fields the plugin knows.
fn manifest_size(raw: &serde_json::Value) -> Option<u64> {
    raw.get("size")?.as_u64().filter(|&n| n > 0)
}

/// 0 while the size is unknown.
fn fraction(got: u64, total: Option<u64>) -> f32 {
    match total {
        Some(total) if total > 0 => (got as f64 / total as f64).min(1.0) as f32,
        _ => 0.0,
    }
}

fn check_error(e: tauri_plugin_updater::Error) -> MoryError {
    use tauri_plugin_updater::Error as E;
    match &e {
        // An answer that is not JSON is the server's fault, not the line's.
        E::Reqwest(r) if r.is_decode() => MoryError::UpdateServer(e.to_string()),
        _ => download_error(e),
    }
}

fn download_error(e: tauri_plugin_updater::Error) -> MoryError {
    use tauri_plugin_updater::Error as E;
    tracing::warn!("update: {e}");
    match e {
        E::Reqwest(_) => MoryError::UpdateOffline(e.to_string()),
        E::Minisign(_)
        | E::Base64(_)
        | E::SignatureUtf8(_)
        | E::SignedVersionMismatch { .. }
        | E::MissingSignedVersion => MoryError::UpdateSignature(e.to_string()),
        E::Io(io) => MoryError::from(io),
        _ => MoryError::UpdateServer(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri_plugin_updater::Error as E;

    #[test]
    fn only_a_folder_with_the_uninstaller_is_updated() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(installed_in(dir.path()), Err(MoryError::UpdateNotInstalled)));
        fs::write(dir.path().join("uninstall.exe"), b"x").unwrap();
        assert_eq!(installed_in(dir.path()).unwrap(), dir.path());
    }

    #[test]
    fn a_forged_or_renamed_release_is_a_signature_error() {
        let mismatch = E::SignedVersionMismatch { signed: "3.3.7".into(), announced: "9.0.0".into() };
        for e in [mismatch, E::MissingSignedVersion, E::SignatureUtf8("x".into())] {
            assert_eq!(download_error(e).code(), "updateSignature");
        }
    }

    #[test]
    fn no_release_is_a_server_error() {
        assert_eq!(check_error(E::ReleaseNotFound).code(), "updateServer");
        assert_eq!(check_error(E::TargetsNotFound(vec![])).code(), "updateServer");
        assert_eq!(download_error(E::Network("404".into())).code(), "updateServer");
    }

    #[test]
    fn the_installer_gets_the_folder_whole() {
        let args = setup_args(Path::new(r"C:\Program Files\mory tools"), 42, "ru");
        let expected = ["--update", "--dir", r"C:\Program Files\mory tools", "--wait", "42", "--lang", "ru"];
        assert_eq!(args, expected.map(OsString::from));
    }

    #[test]
    fn progress_needs_a_size() {
        assert_eq!(fraction(5, Some(10)), 0.5);
        assert_eq!(fraction(20, Some(10)), 1.0);
        assert_eq!(fraction(5, None), 0.0);
        assert_eq!(fraction(5, Some(0)), 0.0);
    }

    #[test]
    fn the_size_is_read_from_the_manifest() {
        assert_eq!(manifest_size(&serde_json::json!({ "size": 17783808 })), Some(17783808));
        assert_eq!(manifest_size(&serde_json::json!({ "size": 0 })), None);
        assert_eq!(manifest_size(&serde_json::json!({})), None);
    }
}
