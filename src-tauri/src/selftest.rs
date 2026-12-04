//! Self-test (docs/MACOS.md, stage 2): `morytools --self-test` or the button in
//! Settings → About. The tools run on pictures made in code
//! (`mory_tools::selftest`); with them go the system, the packs, the WebView's
//! answers (from the button) and the end of the log, all in one zip in
//! Downloads, for someone to send back. Nothing of the user's goes in: the log
//! has every path replaced (`scrub_line`).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use mory_core::{JobContext, MoryError, MoryResult};
use serde_json::{json, Value};

/// Lines of the newest log taken.
const LOG_LINES: usize = 3000;

/// Runs the checks and writes the zip; returns its path and whether every
/// check passed. `frontend`: what the WebView found (the button), or None (the
/// command line).
pub fn build(frontend: Option<Value>, ctx: &JobContext) -> MoryResult<(PathBuf, bool)> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let work =
        std::env::temp_dir().join("morytools").join(format!("self-test-{}-{stamp}", std::process::id()));
    let checks = mory_tools::selftest::run(&work, ctx, |c| {
        tracing::info!(
            "self-test {}: {} ({} ms) {}",
            c.name,
            if c.ok { "ok" } else { "FAILED" },
            c.ms,
            c.detail
        );
    });
    let result = checks.and_then(|checks| {
        // The Editor's checks run in the WebView (src/lib/selftest-editor.ts) and count too.
        let editor_ok = frontend
            .as_ref()
            .and_then(|f| f.pointer("/editor/passed"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let passed = checks.iter().all(|c| c.ok) && editor_ok;
        let report = json!({
            "version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "osVersion": os_version(),
            "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
            "packs": crate::commands::list_packs()
                .into_iter()
                .filter_map(|p| p.installed.map(|m| json!({ "id": p.id, "version": m.version })))
                .collect::<Vec<_>>(),
            "passed": passed,
            "checks": checks,
            "frontend": frontend,
        });
        let dest = destination(stamp);
        write_zip(&dest, &report, &work.join("out"))?;
        Ok((dest, passed))
    });
    let _ = fs::remove_dir_all(&work);
    result
}

fn write_zip(dest: &Path, report: &Value, outputs: &Path) -> MoryResult<()> {
    let zip_err = |e: zip::result::ZipError| MoryError::Other(format!("self-test zip: {e}"));
    let mut zip = zip::ZipWriter::new(fs::File::create(dest)?);
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("report.json", options).map_err(zip_err)?;
    zip.write_all(serde_json::to_string_pretty(report).unwrap_or_default().as_bytes())?;
    zip.start_file("log.txt", options).map_err(zip_err)?;
    zip.write_all(log_tail().as_bytes())?;
    if let Ok(entries) = fs::read_dir(outputs) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        files.sort();
        for file in files {
            let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            zip.start_file(format!("out/{name}"), options).map_err(zip_err)?;
            zip.write_all(&fs::read(&file)?)?;
        }
    }
    zip.finish().map_err(zip_err)?;
    Ok(())
}

/// Downloads, else the home folder, else the temp folder.
fn destination(stamp: u64) -> PathBuf {
    let name = format!("morytools-self-test-{}-{stamp}.zip", env!("CARGO_PKG_VERSION"));
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let dir = home
        .as_ref()
        .map(|h| h.join("Downloads"))
        .filter(|d| d.is_dir())
        .or(home)
        .unwrap_or_else(std::env::temp_dir);
    dir.join(name)
}

fn os_version() -> String {
    let output = if cfg!(target_os = "macos") {
        std::process::Command::new("sw_vers").arg("-productVersion").output().ok()
    } else if cfg!(windows) {
        std::process::Command::new("cmd").args(["/C", "ver"]).output().ok()
    } else {
        std::process::Command::new("uname").arg("-r").output().ok()
    };
    output.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// The end of the newest log file, every path and the user's name taken out.
fn log_tail() -> String {
    let newest = fs::read_dir(mory_core::paths::logs_dir()).ok().and_then(|entries| {
        entries
            .flatten()
            .filter(|e| e.path().is_file())
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
            .map(|e| e.path())
    });
    let Some(text) = newest.and_then(|p| fs::read(p).ok()) else {
        return "no log\n".into();
    };
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().collect();
    let user = std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default();
    let mut out = String::new();
    for line in &lines[lines.len().saturating_sub(LOG_LINES)..] {
        out.push_str(&scrub_line(line, &user));
        out.push('\n');
    }
    out
}

/// Characters a path in a log line ends at.
const PATH_END: &[char] = &['"', '\'', ')', ']', '>', ',', ';', '`'];

/// `line` with every absolute path replaced by `<path>` (its extension kept,
/// when short) and the user's name by `<user>`. Unquoted paths with spaces run
/// to the end of the line: more is lost, nothing leaks.
pub fn scrub_line(line: &str, user: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let before = if i == 0 { ' ' } else { chars[i - 1] };
        let boundary =
            before.is_whitespace() || matches!(before, '"' | '\'' | '(' | '[' | '=' | ':' | '<' | '`');
        let drive = chars.get(i).is_some_and(|c| c.is_ascii_alphabetic())
            && chars.get(i + 1) == Some(&':')
            && matches!(chars.get(i + 2), Some('\\' | '/'));
        let unix = chars[i] == '/'
            && before != ':'
            && chars.get(i + 1).is_some_and(|c| c.is_alphanumeric() || *c == '.');
        let tilde = chars[i] == '~' && matches!(chars.get(i + 1), Some('\\' | '/'));
        let unc = chars[i] == '\\' && chars.get(i + 1) == Some(&'\\');
        if boundary && (drive || unix || tilde || unc) {
            let mut end = i;
            while end < chars.len() && !PATH_END.contains(&chars[end]) {
                end += 1;
            }
            let path: String = chars[i..end].iter().collect::<String>().trim_end().to_string();
            let taken = path.chars().count();
            out.push_str("<path>");
            if let Some(ext) = path.rsplit_once('.').map(|(_, e)| e) {
                if (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
                    out.push('.');
                    out.push_str(ext);
                }
            }
            i += taken;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    if user.chars().count() >= 3 {
        out = out.replace(user, "<user>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_the_user_leave_the_log() {
        let s = |l: &str| scrub_line(l, "anna");
        assert_eq!(s(r#"opened "C:\Users\anna\Pictures\cat 1.png" ok"#), r#"opened "<path>.png" ok"#);
        assert_eq!(s("staged /Users/anna/Library/x/out.webp, 10 bytes"), "staged <path>.webp, 10 bytes");
        assert_eq!(s("dir: ~/Pictures/holiday"), "dir: <path>");
        assert_eq!(s("unquoted /Users/anna/My Photos/a b.jpg"), "unquoted <path>.jpg");
        assert_eq!(s(r"share \\server\anna\x.psd"), "share <path>.psd");
        // Not paths: fractions, sizes, URLs keep their text; the name still goes.
        assert_eq!(
            s("1/2 done, 1024x681, https://example.com/a"),
            "1/2 done, 1024x681, https://example.com/a"
        );
        assert_eq!(s("hello anna"), "hello <user>");
    }
}
