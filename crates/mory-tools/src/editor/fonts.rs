//! Installed font families (Windows, macOS) for the Editor's text tool.

use std::collections::BTreeMap;
#[cfg(any(windows, target_os = "macos"))]
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;

/// Lower-case family -> (family as named in the font, the file it is in).
type Fonts = BTreeMap<String, (String, Option<PathBuf>)>;

static FONTS: Mutex<Option<Fonts>> = Mutex::new(None);

/// Enumerate once per process. Registry values cover both machine and user installs.
pub fn installed_families() -> Vec<String> {
    let mut cache = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    cache.get_or_insert_with(discover).values().map(|(family, _)| family.clone()).collect()
}

/// The font file of an installed family, for the Editor to load it itself:
/// WebView2 reads the system fonts once when it starts, so a font installed
/// while morytools runs is in this list but not in the browser. A family not
/// seen yet triggers one new scan, for fonts installed since the last one.
pub fn font_file(family: &str) -> Option<PathBuf> {
    let key = family.to_lowercase();
    let mut cache = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    if !cache.as_ref().is_some_and(|f| f.contains_key(&key)) {
        *cache = Some(discover());
    }
    cache.as_ref()?.get(&key)?.1.clone()
}

/// Drops the cached list: the next call scans again (a font was installed).
pub fn forget() {
    *FONTS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
pub(crate) fn face_families_for_test(data: &[u8]) -> Vec<String> {
    face_families(data, 0)
}

fn discover() -> Fonts {
    #[cfg(windows)]
    {
        let script = r#"[Console]::OutputEncoding = [Text.Encoding]::UTF8; foreach ($hive in @('HKEY_LOCAL_MACHINE','HKEY_CURRENT_USER')) { $key = 'Registry::' + $hive + '\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts'; try { $item = Get-Item -LiteralPath $key -ErrorAction Stop; foreach ($name in $item.GetValueNames()) { $value = $item.GetValue($name); if ($value -is [string]) { [Console]::WriteLine($hive + "`t" + $name + "`t" + $value) } } } catch {} }"#;
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .output();
        let mut names = BTreeMap::new();
        if let Ok(output) = output {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let mut fields = line.splitn(3, '\t');
                let (Some(hive), Some(registry_name), Some(value)) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                let font_path = resolve_font_path(hive, value);
                let from_file = font_path.as_deref().and_then(font_file_families);
                if let Some(families) = from_file {
                    for family in families {
                        insert(&mut names, family, font_path.clone());
                    }
                } else if let Some(family) = cleanup_registry_name(registry_name) {
                    insert(&mut names, family, font_path.clone());
                }
            }
        }
        names
    }
    #[cfg(target_os = "macos")]
    {
        let mut names = Fonts::new();
        let mut files = Vec::new();
        for dir in ["/System/Library/Fonts", "/Library/Fonts"] {
            font_files(Path::new(dir), 0, &mut files);
        }
        if let Some(home) = std::env::var_os("HOME") {
            font_files(&PathBuf::from(home).join("Library/Fonts"), 0, &mut files);
        }
        files.sort();
        for path in files {
            for family in font_file_families(&path).unwrap_or_default() {
                // ".SF NS" and the like are the system's own, not for documents.
                if !family.starts_with('.') {
                    insert(&mut names, family, Some(path.clone()));
                }
            }
        }
        names
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Fonts::new()
    }
}

/// Font files under `dir`, `Supplemental` and the like included.
#[cfg(target_os = "macos")]
fn font_files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            if depth < 4 {
                font_files(&path, depth + 1, out);
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["ttf", "otf", "ttc", "otc"].contains(&e.to_ascii_lowercase().as_str()))
        {
            out.push(path);
        }
    }
}

/// The first file seen for a family wins (its regular face is usually listed
/// first); a later entry only fills in a file the first one lacked.
#[cfg(any(windows, target_os = "macos", test))]
fn insert(names: &mut Fonts, family: String, path: Option<PathBuf>) {
    let entry = names.entry(family.to_lowercase()).or_insert((family, None));
    if entry.1.is_none() {
        entry.1 = path;
    }
}

#[cfg(any(windows, test))]
fn cleanup_registry_name(name: &str) -> Option<String> {
    let mut name = name.trim();
    for suffix in [" (TrueType)", " (OpenType)", " (Type 1)"] {
        if let Some(short) = name.strip_suffix(suffix) {
            name = short.trim_end();
            break;
        }
    }
    // Strip only trailing style words. Family names such as "Arial Black" are
    // preserved when the font's name table is available, which is preferred.
    let mut words: Vec<&str> = name.split_whitespace().collect();
    while words.len() > 1
        && matches!(
            words.last().map(|s| s.to_ascii_lowercase()).as_deref(),
            Some(
                "bold"
                    | "italic"
                    | "oblique"
                    | "regular"
                    | "medium"
                    | "light"
                    | "semibold"
                    | "demibold"
                    | "extrabold"
                    | "ultrabold"
                    | "extralight"
                    | "ultralight"
                    | "thin"
                    | "black"
                    | "heavy"
                    | "condensed"
                    | "narrow"
            )
        )
    {
        words.pop();
    }
    let family = words.join(" ");
    (!family.is_empty()).then_some(family)
}

#[cfg(windows)]
fn resolve_font_path(hive: &str, value: &str) -> Option<PathBuf> {
    let value = value.trim().trim_matches('"');
    if value.is_empty() {
        return None;
    }
    let direct = PathBuf::from(value);
    if direct.is_file() {
        return Some(direct);
    }
    let base = if hive == "HKEY_CURRENT_USER" {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?.join("Microsoft/Windows/Fonts")
    } else {
        std::env::var_os("WINDIR").map(PathBuf::from)?.join("Fonts")
    };
    let path = base.join(value);
    path.is_file().then_some(path)
}

#[cfg(any(windows, target_os = "macos"))]
fn font_file_families(path: &Path) -> Option<Vec<String>> {
    let data = std::fs::read(path).ok()?;
    let offsets: Vec<usize> = if data.starts_with(b"ttcf") {
        let count = be32(&data, 8)? as usize;
        if count > 256 {
            return None;
        }
        (0..count).filter_map(|i| be32(&data, 12 + 4 * i).map(|n| n as usize)).collect()
    } else {
        vec![0]
    };
    let mut names = Fonts::new();
    for offset in offsets {
        for family in face_families(&data, offset) {
            insert(&mut names, family, None);
        }
    }
    (!names.is_empty()).then(|| names.into_values().map(|(family, _)| family).collect())
}

#[cfg(any(windows, target_os = "macos", test))]
fn be16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

#[cfg(any(windows, target_os = "macos", test))]
fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

#[cfg(any(windows, target_os = "macos", test))]
fn face_families(data: &[u8], face: usize) -> Vec<String> {
    let Some(tables) = be16(data, face + 4).map(usize::from) else { return Vec::new() };
    if tables > 512 {
        return Vec::new();
    }
    let mut name_at = None;
    for i in 0..tables {
        let Some(at) = face.checked_add(12 + i * 16) else { break };
        if data.get(at..at + 4) == Some(b"name") {
            name_at = be32(data, at + 8).map(|n| n as usize);
            break;
        }
    }
    let Some(at) = name_at else { return Vec::new() };
    let Some(count) = be16(data, at + 2).map(usize::from) else { return Vec::new() };
    let Some(storage) = be16(data, at + 4).map(usize::from) else { return Vec::new() };
    if count > 4096 {
        return Vec::new();
    }
    // One family per face: the typographic family (ID 16) over the legacy one
    // (ID 1), and within each the US-English record over other English ones,
    // over any Windows record, over Unicode-platform ones. Without this every
    // localized name ("맑은 고딕" for Malgun Gothic) became a family of its own.
    let mut best: [Option<(u8, String)>; 2] = [None, None];
    for i in 0..count {
        let Some(record) = at.checked_add(6 + 12 * i) else { break };
        let Some(platform) = be16(data, record) else { continue };
        let Some(language) = be16(data, record + 4) else { continue };
        let Some(id) = be16(data, record + 6) else { continue };
        // Some of Apple's own fonts name themselves only in Mac Roman.
        let mac_roman = cfg!(target_os = "macos") && platform == 1 && language == 0;
        if !matches!(id, 1 | 16) || !(matches!(platform, 0 | 3) || mac_roman) {
            continue;
        }
        let (Some(len), Some(pos)) = (be16(data, record + 8), be16(data, record + 10)) else { continue };
        let Some(start) = at.checked_add(storage).and_then(|n| n.checked_add(pos as usize)) else { continue };
        let Some(raw) = data.get(start..start.saturating_add(len as usize)) else { continue };
        if !mac_roman && raw.len() % 2 != 0 {
            continue;
        }
        if mac_roman && !raw.is_ascii() {
            continue;
        }
        let family = if mac_roman {
            String::from_utf8_lossy(raw).into_owned()
        } else {
            String::from_utf16_lossy(
                &raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>(),
            )
        };
        let family = family.trim().to_string();
        if family.is_empty() {
            continue;
        }
        let rank = name_rank(platform, language);
        let slot = &mut best[usize::from(id == 16)];
        if slot.as_ref().is_none_or(|(r, _)| rank > *r) {
            *slot = Some((rank, family));
        }
    }
    let [legacy, preferred] = best;
    preferred.or(legacy).map(|(_, family)| vec![family]).unwrap_or_default()
}

/// How good a name record is for the font list: US English first.
#[cfg(any(windows, target_os = "macos", test))]
fn name_rank(platform: u16, language: u16) -> u8 {
    match (platform, language) {
        (3, 0x0409) => 3,
        (3, l) if l & 0xff == 0x09 => 2,
        (3, _) => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_name_cleanup_groups_styles() {
        assert_eq!(cleanup_registry_name("Segoe UI Semibold (TrueType)"), Some("Segoe UI".into()));
        assert_eq!(cleanup_registry_name("Acme Condensed Bold Italic (OpenType)"), Some("Acme".into()));
        assert_eq!(cleanup_registry_name("Noto Sans Regular"), Some("Noto Sans".into()));
        assert_eq!(cleanup_registry_name("Black (TrueType)"), Some("Black".into()));
    }

    #[test]
    fn case_insensitive_dedupe_and_sort() {
        let mut names = Fonts::new();
        insert(&mut names, "Segoe UI".into(), None);
        insert(&mut names, "segoe ui".into(), Some(PathBuf::from("segoeui.ttf")));
        insert(&mut names, "Arial".into(), Some(PathBuf::from("arial.ttf")));
        insert(&mut names, "arial".into(), Some(PathBuf::from("arialbd.ttf")));
        let all: Vec<_> = names.into_values().collect();
        assert_eq!(
            all,
            vec![
                ("Arial".to_string(), Some(PathBuf::from("arial.ttf"))),
                ("Segoe UI".to_string(), Some(PathBuf::from("segoeui.ttf"))),
            ]
        );
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn installed_families_are_available_and_sorted() {
        let names = installed_families();
        assert!(!names.is_empty());
        assert!(names.windows(2).all(|pair| pair[0].to_lowercase() < pair[1].to_lowercase()));
        assert!(names.iter().all(|n| !n.starts_with('.')) || cfg!(windows));
        assert!(font_file("Arial").is_some_and(|p| p.is_file()));
    }
}
