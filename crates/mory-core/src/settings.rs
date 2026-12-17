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

/// 2 (2.3.6): Texture Ripper, Create ICO, Metadata, Color Picker, Sprite
/// Sheet and Repix leave the default Explorer menu; see [`migrate`].
pub const SETTINGS_VERSION: u32 = 2;

/// Tools that are off in the Explorer menu by default since settings
/// version 2 (the author, 2.3.6): they stay in the app and can be ticked in
/// Settings → Explorer menu.
const MENU_OFF_SINCE_V2: [ToolId; 6] = [
    ToolId::TextureRipper,
    ToolId::IcoGenerator,
    ToolId::Metadata,
    ToolId::ColorPicker,
    ToolId::SpriteSheet,
    ToolId::Repix,
];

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
    pub editor: EditorSettings,
    pub downloader: DownloaderSettings,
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
            editor: EditorSettings::default(),
            downloader: DownloaderSettings::default(),
            hotkeys: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GeneralSettings {
    /// `"system"` or a locale code from [`crate::i18n::LOCALES`] (docs/ARCHITECTURE.md, i18n).
    pub language: String,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self { language: "system".into() }
    }
}

/// The app's two skins over one layout (D-072): Foundry, the default, and
/// Simple, a flat design with Rebuffer's colour themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Design {
    #[default]
    Foundry,
    Simple,
}

impl Design {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "foundry" => Some(Self::Foundry),
            "simple" => Some(Self::Simple),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Foundry => "foundry",
            Self::Simple => "simple",
        }
    }
}

/// The Simple design's colours (D-072, src/lib/theme/colors.ts): five picked
/// colours, everything else is derived in the UI. Hex `#rrggbb`; the UI
/// replaces anything it cannot read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeColors {
    pub base: String,
    pub accent: String,
    pub text: String,
    pub board: String,
    pub work: String,
}

impl Default for ThemeColors {
    /// The Photoshop preset.
    fn default() -> Self {
        Self {
            base: "#535353".into(),
            accent: "#1473e6".into(),
            text: "#f0f0f0".into(),
            board: "#282828".into(),
            work: "#282828".into(),
        }
    }
}

/// A theme the user saved in the theme editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserTheme {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub colors: ThemeColors,
}

/// Only the Simple design reads `theme`, `colors` and `user_themes`; Foundry
/// has one palette. Files from before 0.7.9 still carry `accent`, which serde
/// skips, and maybe an old `theme` name, which still names a preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppearanceSettings {
    #[serde(deserialize_with = "design_or_default")]
    pub design: Design,
    /// The preset the colours came from; "" = the user's unsaved colours.
    pub theme: String,
    pub colors: ThemeColors,
    pub user_themes: Vec<UserTheme>,
    pub reduced_motion: bool,
    /// Interface size in percent of the layout's own size; 0 = auto, which
    /// shrinks it only on screens too small for it, such as laptops (D-125).
    pub ui_scale: u32,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            design: Design::Foundry,
            theme: DEFAULT_THEME.into(),
            colors: ThemeColors::default(),
            user_themes: Vec::new(),
            reduced_motion: false,
            ui_scale: 0,
        }
    }
}

pub const DEFAULT_THEME: &str = "photoshop";

/// A design written by a newer version must not throw the whole file away.
fn design_or_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Design, D::Error> {
    let text = String::deserialize(d)?;
    Ok(Design::parse(&text).unwrap_or_default())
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
                ToolId::CropStretch,
            ],
            quick_progress: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EditorSettings {
    /// Folder of Photoshop `.grd` gradient presets the Editor lists and saves
    /// into. `None` = `Documents\morytools\Gradients`.
    pub gradient_folder: Option<PathBuf>,
    /// Dragged things stick to the edges of the canvas and of other layers.
    pub snap_edges: bool,
    /// Dragged things also stick to the vertical and horizontal centre lines
    /// of the canvas and of other layers.
    pub snap_centers: bool,
    /// The colour space of PSD files without a profile: "srgb" or "adobeRgb"
    /// (Photoshop shows them in its working RGB, often Adobe RGB).
    pub psd_untagged: String,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self { gradient_folder: None, snap_edges: true, snap_centers: true, psd_untagged: "srgb".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DownloaderSettings {
    /// Keep yt-dlp up to date on its own (sites break old versions).
    pub auto_update: bool,
    /// Take yt-dlp's nightly builds instead of its releases.
    pub nightly: bool,
    /// Save each finished download into the folder without asking.
    pub save_when_done: bool,
    /// Where downloads are saved. `None` = the output folder.
    pub folder: Option<PathBuf>,
    /// The last choice, for the next link: "video" or "audio".
    pub mode: String,
    /// Largest video size, its smaller side in pixels. `None` = the best.
    pub height: Option<u32>,
    /// "mp3" or "m4a".
    pub audio_format: String,
    /// MP3 bit rate, kbps.
    pub bitrate: u32,
    /// Title, artist and cover inside the audio file.
    pub tags: bool,
    /// Turn a picture that is not H.264 into H.264.
    pub h264: bool,
}

impl Default for DownloaderSettings {
    fn default() -> Self {
        Self {
            auto_update: true,
            nightly: false,
            save_when_done: true,
            folder: None,
            mode: "video".into(),
            height: Some(1080),
            audio_format: "mp3".into(),
            bitrate: 192,
            tags: true,
            h264: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdateSettings {
    pub check_on_start: bool,
    /// The version the user answered "Later" to: its window does not open by
    /// itself again, only the lamp in the title bar stays lit (D-100).
    pub dismissed: Option<String>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { check_on_start: true, dismissed: None }
    }
}

/// Loads settings, never failing: missing file → defaults; broken file →
/// moved aside to `*.bad`, defaults returned.
pub fn load(path: &Path) -> Settings {
    match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Settings>(&text) {
            Ok(s) => migrate(s),
            Err(_) => {
                let _ = fs::rename(path, path.with_extension("json.bad"));
                Settings::default()
            }
        },
        Err(_) => Settings::default(),
    }
}

/// Brings a file written by an older version up to [`SETTINGS_VERSION`].
/// Runs once per file: the bumped version is stored with the next save.
fn migrate(mut s: Settings) -> Settings {
    if s.version < 2 {
        s.shell.tools.retain(|t| !MENU_OFF_SINCE_V2.contains(t));
    }
    s.version = SETTINGS_VERSION;
    s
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
    fn v1_file_drops_minor_tools_from_explorer_menu() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let json = r#"{"version":1,"shell":{"tools":["compress","texture-ripper","ico-generator","metadata","color-picker","sprite-sheet","repix","pdf-editor"]}}"#;
        fs::write(&path, json).unwrap();
        let s = load(&path);
        assert_eq!(s.version, SETTINGS_VERSION);
        assert_eq!(s.shell.tools, vec![ToolId::Compress, ToolId::PdfEditor]);
    }

    #[test]
    fn editor_snapping_is_on_for_old_files() {
        let old: Settings = serde_json::from_str(r#"{"editor":{"gradientFolder":null}}"#).unwrap();
        assert!(old.editor.snap_edges && old.editor.snap_centers);
        let off: Settings = serde_json::from_str(r#"{"editor":{"snapCenters":false}}"#).unwrap();
        assert!(off.editor.snap_edges && !off.editor.snap_centers);
    }

    #[test]
    fn v2_file_keeps_ticked_minor_tools() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut s = Settings::default();
        s.shell.tools.push(ToolId::Repix);
        save(&path, &s).unwrap();
        assert!(load(&path).shell.tools.contains(&ToolId::Repix));
    }

    #[test]
    fn default_menu_has_no_minor_tools() {
        let tools = Settings::default().shell.tools;
        assert!(MENU_OFF_SINCE_V2.iter().all(|t| !tools.contains(t)));
    }

    #[test]
    fn partial_file_fills_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        // A pre-Foundry file: `accent` was retired (D-047), `theme` is read
        // again for the Simple design (D-072).
        fs::write(
            &path,
            r##"{ "appearance": { "theme": "wine", "accent": "#ff0000", "reducedMotion": true }, "futureField": 1 }"##,
        )
        .unwrap();
        let s = load(&path);
        assert!(s.appearance.reduced_motion);
        assert_eq!(s.appearance.theme, "wine");
        assert_eq!(s.appearance.design, Design::Foundry);
        assert!(s.privacy.strip_metadata);
        assert_eq!(s.output.name_template, DEFAULT_TEMPLATE);
    }

    #[test]
    fn design_round_trips_and_unknown_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut s = Settings::default();
        assert_eq!(s.appearance.design, Design::Foundry);
        assert_eq!(s.appearance.theme, DEFAULT_THEME);
        s.appearance.design = Design::Simple;
        s.appearance.theme = String::new();
        s.appearance.colors.accent = "#ff0000".into();
        s.appearance.user_themes.push(UserTheme {
            id: "user-1".into(),
            name: "Mine".into(),
            colors: s.appearance.colors.clone(),
        });
        save(&path, &s).unwrap();
        assert_eq!(load(&path).appearance, s.appearance);
        fs::write(&path, r#"{ "appearance": { "design": "chrome", "reducedMotion": true } }"#).unwrap();
        let s = load(&path);
        assert_eq!(s.appearance.design, Design::Foundry);
        assert!(s.appearance.reduced_motion);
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
