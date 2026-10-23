//! Output file names: the template from Settings → Output, Windows-safe
//! sanitising, and what to do when the name is taken.
//!
//! Template placeholders (docs/UX.md, "Имена файлов"):
//!
//! | placeholder | value                                   |
//! |-------------|-----------------------------------------|
//! | `{name}`    | original file name without extension    |
//! | `{tool}`    | tool suffix: `compressed`, `resized`, … |
//! | `{w}` `{h}` | output width / height (empty if n/a)    |
//! | `{date}`    | `YYYY-MM-DD`, supplied by the caller    |
//!
//! The extension is never part of the template: it is decided by the tool
//! (Compress keeps it, the converter changes it) and appended afterwards.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DEFAULT_TEMPLATE: &str = "{name}_{tool}";

#[derive(Debug, Clone, Default)]
pub struct NameParts<'a> {
    pub stem: &'a str,
    pub tool_suffix: &'a str,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub date: Option<&'a str>,
}

/// Fills the template. Unknown `{placeholders}` are left as written so a typo
/// is visible in the result rather than silently swallowed.
pub fn render_template(template: &str, parts: &NameParts<'_>) -> String {
    let template = if template.trim().is_empty() { DEFAULT_TEMPLATE } else { template };
    let num = |v: Option<u32>| v.map(|n| n.to_string()).unwrap_or_default();
    let rendered = template
        .replace("{name}", parts.stem)
        .replace("{tool}", parts.tool_suffix)
        .replace("{w}", &num(parts.width))
        .replace("{h}", &num(parts.height))
        .replace("{date}", parts.date.unwrap_or(""));
    let clean = sanitize_file_stem(&rendered);
    if clean.is_empty() {
        sanitize_file_stem(parts.stem)
    } else {
        clean
    }
}

/// `YYYY-MM-DD` for a Unix timestamp, in UTC (Howard Hinnant's
/// civil-from-days; no date crate needed for one placeholder).
pub fn date_string(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Today's date for `{date}`.
pub fn today() -> String {
    let secs =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    date_string(secs)
}

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
    "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Makes a stem valid on NTFS: no `<>:"/\|?*` or control characters, no
/// trailing dots or spaces, not a reserved device name.
pub fn sanitize_file_stem(stem: &str) -> String {
    let mut out: String = stem
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) < 32 => '_',
            c => c,
        })
        .collect();
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    let trimmed = out.trim_start().to_string();
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(&trimmed)) {
        format!("{trimmed}_")
    } else {
        trimmed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ConflictPolicy {
    /// `name.png` → `name (2).png` → `name (3).png`, like Explorer.
    #[default]
    AddNumber,
    Overwrite,
    /// The UI asks; a quick action (no UI) falls back to `AddNumber`.
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// Write here.
    Write(PathBuf),
    /// The path is taken and the policy is `Ask`: the caller must prompt.
    NeedsAnswer(PathBuf),
}

/// Picks the final path for `stem.ext` inside `dir`.
///
/// `exists` is injected so tests do not touch the disk and the app can check
/// against files it is about to write in the same batch.
pub fn resolve_conflict(
    dir: &Path,
    stem: &str,
    ext: &str,
    policy: ConflictPolicy,
    exists: impl Fn(&Path) -> bool,
) -> Resolved {
    let file = |s: &str| {
        if ext.is_empty() {
            dir.join(s)
        } else {
            dir.join(format!("{s}.{ext}"))
        }
    };
    let first = file(stem);
    if !exists(&first) {
        return Resolved::Write(first);
    }
    match policy {
        ConflictPolicy::Overwrite => Resolved::Write(first),
        ConflictPolicy::Ask => Resolved::NeedsAnswer(first),
        ConflictPolicy::AddNumber => {
            for n in 2..10_000u32 {
                let candidate = file(&format!("{stem} ({n})"));
                if !exists(&candidate) {
                    return Resolved::Write(candidate);
                }
            }
            // 10k files with the same name: give up on pretty numbering.
            Resolved::Write(file(&format!("{stem} ({})", std::process::id())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn parts(stem: &str) -> NameParts<'_> {
        NameParts {
            stem,
            tool_suffix: "compressed",
            width: Some(640),
            height: Some(480),
            date: Some("2026-10-23"),
        }
    }

    #[test]
    fn default_template() {
        assert_eq!(render_template(DEFAULT_TEMPLATE, &parts("photo")), "photo_compressed");
    }

    #[test]
    fn all_placeholders() {
        let t = "{date} {name}-{w}x{h}-{tool}";
        assert_eq!(render_template(t, &parts("cat")), "2026-10-23 cat-640x480-compressed");
    }

    #[test]
    fn empty_template_falls_back_to_default() {
        assert_eq!(render_template("   ", &parts("a")), "a_compressed");
    }

    #[test]
    fn unknown_placeholder_is_kept() {
        assert_eq!(render_template("{name}{oops}", &parts("a")), "a{oops}");
    }

    #[test]
    fn dates() {
        assert_eq!(date_string(0), "1970-01-01");
        assert_eq!(date_string(951_782_400), "2000-02-29");
        assert_eq!(date_string(1_792_713_600), "2026-10-23");
    }

    #[test]
    fn sanitizes_windows_names() {
        assert_eq!(sanitize_file_stem("a:b*c?"), "a_b_c_");
        assert_eq!(sanitize_file_stem("trail. . "), "trail");
        assert_eq!(sanitize_file_stem("con"), "con_");
        assert_eq!(sanitize_file_stem("Фото 1"), "Фото 1");
    }

    #[test]
    fn conflict_add_number() {
        let taken: HashSet<PathBuf> =
            [PathBuf::from("out/a.png"), PathBuf::from("out/a (2).png")].into_iter().collect();
        let r =
            resolve_conflict(Path::new("out"), "a", "png", ConflictPolicy::AddNumber, |p| taken.contains(p));
        assert_eq!(r, Resolved::Write(PathBuf::from("out/a (3).png")));
    }

    #[test]
    fn conflict_overwrite_and_ask() {
        let r = resolve_conflict(Path::new("o"), "a", "png", ConflictPolicy::Overwrite, |_| true);
        assert_eq!(r, Resolved::Write(PathBuf::from("o/a.png")));
        let r = resolve_conflict(Path::new("o"), "a", "png", ConflictPolicy::Ask, |_| true);
        assert_eq!(r, Resolved::NeedsAnswer(PathBuf::from("o/a.png")));
    }

    #[test]
    fn no_conflict_writes_first_choice() {
        let r = resolve_conflict(Path::new("o"), "a", "", ConflictPolicy::Ask, |_| false);
        assert_eq!(r, Resolved::Write(PathBuf::from("o/a")));
    }
}
