//! Keeping the yt-dlp pack up to date (D-087).
//!
//! Sites change every few weeks and break old yt-dlp versions, so unlike the
//! other packs this one is not pinned: the latest release's checksum list is
//! compared with the installed program, and a newer one replaces it after its
//! checksum matched and it started. Needs Allow network (the caller checks).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mory_core::{JobContext, MoryError, MoryResult};

use crate::install::{self, pack_err, MANIFEST};
use crate::packs::{Packs, YTDLP};
use crate::runner;

const RELEASES: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const NIGHTLY: &str = "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/latest/download";
/// The release's file for this platform.
const EXE: &str = if cfg!(target_os = "macos") { "yt-dlp_macos" } else { "yt-dlp.exe" };
const EXE_IN_PACK: &str = if cfg!(windows) { "bin/yt-dlp.exe" } else { "bin/yt-dlp" };
/// For the progress only: the real size is whatever the release has.
const ABOUT_BYTES: u64 = 24_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub version: String,
    /// A newer program replaced the old one.
    pub updated: bool,
}

/// The installed version, or `None` without the pack.
pub fn version(packs: &Packs) -> Option<String> {
    install::read_manifest(packs, YTDLP).map(|m| m.version)
}

fn check_file(packs: &Packs) -> PathBuf {
    packs.dir(YTDLP).join("last-check")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// When the last successful check was, seconds since 1970.
pub fn last_check(packs: &Packs) -> Option<u64> {
    fs::read_to_string(check_file(packs)).ok()?.trim().parse().ok()
}

/// Whether the last check is older than `age`. A clock set back counts too.
pub fn due(packs: &Packs, age: Duration) -> bool {
    last_check(packs).is_none_or(|t| now().checked_sub(t).is_none_or(|s| s >= age.as_secs()))
}

/// The checksum of `file` in a `SHA2-256SUMS` list.
fn sum_of(list: &str, file: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let (sum, name) = line.split_once(char::is_whitespace)?;
        let good = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
        (good && name.trim().trim_start_matches('*') == file).then(|| sum.to_ascii_lowercase())
    })
}

/// `2026.11.23` or `2026.11.24.232653`, the way yt-dlp prints it.
fn looks_like_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    (3..=4).contains(&parts.len())
        && parts[0].len() == 4
        && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn version_of(exe: &Path, ctx: &JobContext) -> MoryResult<String> {
    let mut found = None;
    runner::run(exe, &["--ignore-config".into(), "--version".into()], ctx, |_, line| {
        let line = line.trim();
        if looks_like_version(line) {
            found = Some(line.to_string());
        }
        None
    })?;
    found.ok_or_else(|| pack_err("yt-dlp did not report its version"))
}

/// Checks for a newer yt-dlp and installs it. One at a time; downloads that
/// are running keep their own copy (a running program can be renamed).
pub fn update(packs: &Packs, nightly: bool, ctx: &JobContext) -> MoryResult<Update> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());

    let exe = packs.ytdlp()?;
    let base = if nightly { NIGHTLY } else { RELEASES };
    let list = ureq::get(&format!("{base}/SHA2-256SUMS"))
        .config()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .call()
        .and_then(|r| r.into_body().with_config().limit(64 * 1024).read_to_string())
        .map_err(|e| MoryError::DownloadOffline(format!("yt-dlp update check failed: {e}")))?;
    let sum =
        sum_of(&list, EXE).ok_or_else(|| pack_err("no yt-dlp for this system in the release's checksums"))?;
    if install::sha256_file(&exe, ctx)? == sum {
        let _ = fs::write(check_file(packs), now().to_string());
        let version = version(packs).unwrap_or_default();
        return Ok(Update { version, updated: false });
    }

    let fresh = exe.with_file_name("yt-dlp.new.exe");
    let result = install::fetch(&format!("{base}/{EXE}"), &sum, ABOUT_BYTES, &fresh, ctx, 0.95)
        .and_then(|()| Ok(install::mark_executable(&fresh)?))
        .and_then(|()| version_of(&fresh, ctx))
        .and_then(|version| {
            swap(&exe, &fresh)?;
            record(packs, &version, &sum)?;
            Ok(version)
        });
    if result.is_err() {
        let _ = fs::remove_file(&fresh);
    }
    let version = result?;
    let _ = fs::write(check_file(packs), now().to_string());
    tracing::info!(version, "yt-dlp updated");
    Ok(Update { version, updated: true })
}

/// Puts `fresh` in place of `exe`; the old one comes back if that fails.
fn swap(exe: &Path, fresh: &Path) -> MoryResult<()> {
    let old = exe.with_file_name("yt-dlp.old.exe");
    // Left from an update during a download: that copy has ended by now.
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old)?;
    if let Err(e) = fs::rename(fresh, exe) {
        let _ = fs::rename(&old, exe);
        return Err(e.into());
    }
    let _ = fs::remove_file(&old);
    Ok(())
}

/// Writes the new version and checksum into `pack.json`.
fn record(packs: &Packs, version: &str, sum: &str) -> MoryResult<()> {
    let mut manifest =
        install::read_manifest(packs, YTDLP).ok_or_else(|| MoryError::PackMissing(YTDLP.into()))?;
    let dir = packs.dir(YTDLP);
    manifest.version = version.to_string();
    for file in manifest.files.iter_mut().filter(|f| f.path == EXE_IN_PACK) {
        file.sha256 = sum.to_string();
    }
    manifest.size =
        manifest.files.iter().filter_map(|f| fs::metadata(dir.join(&f.path)).ok()).map(|m| m.len()).sum();
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| MoryError::Other(e.to_string()))?;
    let tmp = dir.join("pack.json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, dir.join(MANIFEST))?;
    Ok(())
}

/// Saves a video's cover next to `stem` with the extension it really has.
pub fn cover(url: &str, stem: &Path) -> MoryResult<PathBuf> {
    let net = |e: ureq::Error| MoryError::DownloadOffline(format!("cover: {e}"));
    let data = ureq::get(url)
        .config()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .call()
        .and_then(|r| r.into_body().with_config().limit(8 * 1024 * 1024).read_to_vec())
        .map_err(net)?;
    let ext = picture_ext(&data).ok_or_else(|| MoryError::Image("cover: unknown format".into()))?;
    let path = stem.with_extension(ext);
    fs::write(&path, data)?;
    Ok(path)
}

/// What a WebView can show, by its first bytes.
fn picture_ext(data: &[u8]) -> Option<&'static str> {
    match data {
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::{Manifest, PackFile};

    #[test]
    fn finds_the_checksum_of_the_exact_file() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let list = format!("{a}  yt-dlp_x86.exe\n{b} *{EXE}\nshort  {EXE}\n");
        assert_eq!(sum_of(&list, EXE), Some("b".repeat(64)));
        assert_eq!(sum_of("<html>not a list</html>", EXE), None);
    }

    #[test]
    fn covers_go_by_content() {
        assert_eq!(picture_ext(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
        assert_eq!(picture_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(picture_ext(b"<html>"), None);
    }

    #[test]
    fn knows_versions() {
        assert!(looks_like_version("2026.11.23") && looks_like_version("2026.11.24.232653"));
        assert!(!looks_like_version("Deprecated Feature: x") && !looks_like_version("1.2"));
    }

    fn pack() -> (tempfile::TempDir, Packs) {
        let dir = tempfile::tempdir().unwrap();
        let packs = Packs::new(dir.path());
        fs::create_dir_all(packs.dir(YTDLP).join("bin")).unwrap();
        fs::write(packs.dir(YTDLP).join(EXE_IN_PACK), b"old").unwrap();
        let manifest = Manifest {
            id: YTDLP.into(),
            version: "2026.01.01".into(),
            files: vec![PackFile { path: EXE_IN_PACK.into(), sha256: "0".repeat(64) }],
            licenses: vec![],
            size: 3,
        };
        fs::write(packs.dir(YTDLP).join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        (dir, packs)
    }

    #[test]
    fn swaps_the_program_and_records_it() {
        let (_dir, packs) = pack();
        let exe = packs.dir(YTDLP).join(EXE_IN_PACK);
        let fresh = exe.with_file_name("yt-dlp.new.exe");
        fs::write(&fresh, b"newer").unwrap();
        swap(&exe, &fresh).unwrap();
        record(&packs, "2026.11.23", &"c".repeat(64)).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"newer");
        assert!(!fresh.exists() && !exe.with_file_name("yt-dlp.old.exe").exists());
        let m = install::read_manifest(&packs, YTDLP).unwrap();
        assert_eq!((m.version.as_str(), m.size), ("2026.11.23", 5));
        assert_eq!(m.files[0].sha256, "c".repeat(64));
    }

    #[test]
    fn a_failed_swap_keeps_the_old_program() {
        let (_dir, packs) = pack();
        let exe = packs.dir(YTDLP).join(EXE_IN_PACK);
        assert!(swap(&exe, &exe.with_file_name("missing.exe")).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"old");
    }

    #[test]
    fn checks_are_due_by_age() {
        let (_dir, packs) = pack();
        let hour = Duration::from_secs(3600);
        assert!(due(&packs, hour));
        fs::write(check_file(&packs), now().to_string()).unwrap();
        assert!(!due(&packs, hour) && due(&packs, Duration::ZERO));
        fs::write(check_file(&packs), (now() + 9999).to_string()).unwrap();
        assert!(due(&packs, hour), "a check from the future does not block checks");
    }
}
