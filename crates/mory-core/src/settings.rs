//! The settings file: `%APPDATA%\morytools\settings.json`.
//!
//! Every struct is `#[serde(default)]`, so a file written by an older version
//! (missing fields) or a newer one (extra fields) still loads. A file that does
//! not parse at all is kept as `settings.json.bad` and defaults are used —
//! losing preferences is bad, refusing to start is worse.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::MoryResult;
use crate::naming::{ConflictPolicy, DEFAULT_TEMPLATE};
use crate::tool::ToolId;

pub const SETTINGS_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub version: u32,
    pub general: GeneralSettings,
    pub appearance: AppearanceSettings,
    pub output: OutputSettings,
    pub privacy: PrivacySettings,
    pub performance: PerformanceSettings,
    pub shell: ShellSettings,
    pub updates: UpdateSettings,
    /// Action id → accelerator, e.g. `"save": "Ctrl+S"`. Missing entries use
    /// the defaults from docs/UX.md; only user overrides are stored.
    pub hotkeys: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            general: GeneralSettings::default(),
            appearance: AppearanceSettings::default(),
            output: OutputSettings::default(),
            privacy: PrivacySettings::default(),
            performance: PerformanceSettings::default(),
            shell: ShellSettings::default(),
            updates: UpdateSettings::default(),
            hotkeys: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GeneralSettings {
    /// `"system"` or a locale code. Only `"en"` ships today (docs/ARCHITECTURE.md, i18n).
    pub language: String,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self { language: "system".into() }
    }
}

/// Foundry is the only design (D-047). Files from before 0.7.9 still carry
/// `theme` and `accent`; serde skips them as unknown fields.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppearanceSettings {
    pub reduced_motion: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum OutputLocation {
    /// The output folder below.
    #[default]
    Folder,
    /// Next to the original file. Pasted images (no original) still go to the
    /// output folder.
    NextToOriginal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OutputSettings {
    pub location: OutputLocation,
    /// `None` = `Pictures\morytools`, resolved by the app at runtime.
    pub folder: Option<PathBuf>,
    /// See `naming::render_template`.
    pub name_template: String,
    pub conflict: ConflictPolicy,
    /// After "Save all", open the folder in Explorer.
    pub open_folder_after_save_all: bool,
}

impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            location: OutputLocation::Folder,
            folder: None,
            name_template: DEFAULT_TEMPLATE.into(),
            conflict: ConflictPolicy::AddNumber,
            open_folder_after_save_all: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PrivacySettings {
    /// Strip EXIF/XMP/IPTC/comments from outputs (answer to Q2). EXIF
    /// orientation is applied to the pixels first; a non-sRGB ICC profile is
    /// kept (docs/DECISIONS.md D-008).
    pub strip_metadata: bool,
    /// Master switch for any network use (updates, pack downloads). Offline is
    /// the principle; this makes it enforceable.
    pub allow_network: bool,
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self { strip_metadata: true, allow_network: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct PerformanceSettings {
    /// GPU for Upscale / Remove background / NVENC. `None` = automatic.
    pub gpu_index: Option<u32>,
    /// Tile size for upscaling; 0 = automatic.
    pub upscale_tile: u32,
    /// Extra folder with NCNN upscale models (`.param` + `.bin`), like
    /// Upscayl's "Custom models folder".
    pub upscale_models: Option<PathBuf>,
    /// Worker threads for CPU tools; 0 = number of cores.
    pub threads: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ShellSettings {
    /// Explorer right-click menu (docs/SHELL-INTEGRATION.md).
    pub context_menu: bool,
    /// Which tools appear in it, in order.
    pub tools: Vec<ToolId>,
    /// A small progress window while a quick action runs (2.3.4); off: a
    /// Windows notification at the end only.
    pub quick_progress: bool,
}

impl Default for ShellSettings {
    fn default() -> Self {
        Self {
            context_menu: true,
            tools: vec![
                ToolId::Compress,
                ToolId::Converter,
                ToolId::RemoveBackground,
                ToolId::Upscale,
                ToolId::Metadata,
                ToolId::CropStretch,
                ToolId::TextureRipper,
                ToolId::IcoGenerator,
            ],
            quick_progress: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdateSettings {
    pub check_on_start: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { check_on_start: true }
    }
}

/// Loads settings, never failing: missing file → defaults; broken file →
/// moved aside to `*.bad`, defaults returned.
pub fn load(path: &Path) -> Settings {
    match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Settings>(&text) {
            Ok(s) => s,
            Err(_) => {
                let _ = fs::rename(path, path.with_extension("json.bad"));
                Settings::default()
            }
        },
        Err(_) => Settings::default(),
    }
}

/// Atomic save: write `settings.json.tmp`, flush, rename over the real file.
/// A crash mid-write leaves the previous file intact.
pub fn save(path: &Path, settings: &Settings) -> MoryResult<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_vec_pretty(settings).map_err(|e| crate::MoryError::Other(e.to_string()))?;
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut s = Settings::default();
        s.output.name_template = "{name}-{w}".into();
        s.hotkeys.insert("save".into(), "Ctrl+S".into());
        save(&path, &s).unwrap();
        assert_eq!(load(&path), s);
    }

    #[test]
    fn partial_file_fills_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        // A pre-Foundry file: `theme` and `accent` were retired (D-047).
        fs::write(
            &path,
            r##"{ "appearance": { "theme": "wine", "accent": "#ff0000", "reducedMotion": true }, "futureField": 1 }"##,
        )
        .unwrap();
        let s = load(&path);
        assert!(s.appearance.reduced_motion);
        assert!(s.privacy.strip_metadata);
        assert_eq!(s.output.name_template, DEFAULT_TEMPLATE);
    }

    #[test]
    fn broken_file_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path), Settings::default());
        assert!(dir.path().join("settings.json.bad").exists());
    }
}
