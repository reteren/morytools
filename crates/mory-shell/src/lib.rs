//! Explorer right-click menu (docs/SHELL-INTEGRATION.md).
//!
//! The menu is described as data by [`build_menu`] and written to the registry
//! by [`registry`]. Keeping the description pure means it is unit-tested on any
//! OS and printable from the CLI (`morytools-cli menu-preview image`), while the
//! Windows-only part is a thin writer.
//!
//! Classic menu (on Windows 11 under "Show more options" until stage B):
//!
//! ```text
//! photo.png ▸ morytools ▸ Compress
//!                         Crop & Stretch ▸ 1/2 · 1/4 · Open in morytools…
//!                         Convert to ▸ PNG · JPG · WEBP · AVIF · ICO · Other…
//!                         Upscale ▸ x2 · x4 · Open in morytools…
//!                         Remove background
//!                         Create ICO ▸ Default sizes · Open in morytools…
//!                         Metadata ▸ Strip all · View…
//! ```
//!
//! Only tools that are enabled in Settings *and* implemented (`ready`) are
//! written, so the menu never offers something that does nothing.

use mory_core::{LaunchRequest, MediaKind, ToolId};
use serde::Serialize;

pub mod registry;

/// Every kind the menu can appear on.
pub const MENU_KINDS: [MediaKind; 8] = [
    MediaKind::Image,
    MediaKind::Animated,
    MediaKind::Video,
    MediaKind::Audio,
    MediaKind::Vector,
    MediaKind::Pdf,
    MediaKind::Document,
    MediaKind::Ebook,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MenuItem {
    /// Registry key name. Explorer sorts verbs by key name, hence the prefix.
    pub key: String,
    /// `&` marks an accelerator in MUIVerb, so a literal ampersand is `&&`.
    pub label: String,
    /// What clicking runs. `None` for a submenu.
    pub launch: Option<LaunchRequest>,
    pub children: Vec<MenuItem>,
}

impl MenuItem {
    fn leaf(order: usize, id: &str, label: &str, launch: LaunchRequest) -> MenuItem {
        MenuItem {
            key: format!("{order:02}_{id}"),
            label: label.to_string(),
            launch: Some(launch),
            children: Vec::new(),
        }
    }

    fn submenu(order: usize, id: &str, label: &str, children: Vec<MenuItem>) -> MenuItem {
        MenuItem { key: format!("{order:02}_{id}"), label: label.to_string(), launch: None, children }
    }
}

fn open(tool: ToolId) -> LaunchRequest {
    LaunchRequest { tool: Some(tool), ..Default::default() }
}

fn quick(tool: ToolId, action: Option<&str>) -> LaunchRequest {
    LaunchRequest { tool: Some(tool), action: action.map(str::to_string), quick: true, ..Default::default() }
}

/// English labels. The registry is rewritten when the UI language changes,
/// so translations plug in here once locales exist.
pub fn tool_label(tool: ToolId) -> &'static str {
    match tool {
        ToolId::Compress => "Compress",
        ToolId::CropStretch => "Crop && Stretch",
        ToolId::Converter => "Convert to",
        ToolId::Upscale => "Upscale",
        ToolId::TextureRipper => "Texture Ripper",
        ToolId::RemoveBackground => "Remove background",
        ToolId::IcoGenerator => "Create ICO",
        ToolId::Metadata => "Metadata",
        ToolId::ColorPicker => "Color Picker",
        ToolId::SpriteSheet => "Sprite Sheet",
        ToolId::PdfEditor => "PDF Editor",
        ToolId::Editor => "Editor",
        ToolId::TextStyler => "Text Styler",
        ToolId::Repix => "Repix",
    }
}

/// Target formats offered under "Convert to" for a kind (docs/tools/converter.md):
/// the short list to pick from. Which of them a file really gets is decided by
/// the converter's engines (`converts` in [`build_menu`]).
pub fn convert_targets(kind: MediaKind) -> &'static [&'static str] {
    match kind {
        MediaKind::Image => &["png", "jpg", "webp", "avif", "ico"],
        MediaKind::Animated => &["mp4", "webm", "webp", "png"],
        MediaKind::Video => &["mp4", "webm", "gif", "mp3"],
        MediaKind::Audio => &["mp3", "wav", "flac", "ogg"],
        MediaKind::Vector => &["png", "svg", "pdf"],
        MediaKind::Pdf => &["docx", "pptx", "jpg", "png"],
        MediaKind::Document => &["pdf", "docx", "odt"],
        MediaKind::Ebook => &["epub", "pdf", "mobi", "azw3"],
        MediaKind::Unknown => &[],
    }
}

/// Items of the `morytools ▸` submenu for one file kind.
///
/// `enabled`: tools ticked in Settings → Explorer menu.
/// `ready`: whether a tool can process this file type today.
/// `converts`: whether the file converts into a target format today (an
/// engine makes the pair and its packs are installed).
pub fn build_menu(
    kind: MediaKind,
    enabled: &[ToolId],
    ready: &dyn Fn(ToolId) -> bool,
    converts: &dyn Fn(&str) -> bool,
) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for (i, tool) in ToolId::ALL.into_iter().enumerate() {
        if !tool.in_explorer() || !enabled.contains(&tool) || !ready(tool) || !tool.accepts().contains(&kind)
        {
            continue;
        }
        let order = i + 1;
        let id = tool.as_str();
        let label = tool_label(tool);
        let open_item = |n| MenuItem::leaf(n, "open", "Open in morytools…", open(tool));

        let item = match tool {
            ToolId::Compress | ToolId::RemoveBackground => {
                MenuItem::leaf(order, id, label, quick(tool, None))
            }
            ToolId::CropStretch => {
                // Quick presets are raster-only until the FFmpeg pack lands.
                let mut c = Vec::new();
                if kind.is_raster() {
                    c.push(MenuItem::leaf(1, "half", "1/2", quick(tool, Some("half"))));
                    c.push(MenuItem::leaf(2, "quarter", "1/4", quick(tool, Some("quarter"))));
                }
                c.push(open_item(3));
                MenuItem::submenu(order, id, label, c)
            }
            ToolId::Upscale => MenuItem::submenu(
                order,
                id,
                label,
                vec![
                    MenuItem::leaf(1, "x2", "x2", quick(tool, Some("x2"))),
                    MenuItem::leaf(2, "x4", "x4", quick(tool, Some("x4"))),
                    open_item(3),
                ],
            ),
            ToolId::IcoGenerator => MenuItem::submenu(
                order,
                id,
                label,
                vec![MenuItem::leaf(1, "quick", "Default sizes", quick(tool, None)), open_item(2)],
            ),
            ToolId::Metadata => MenuItem::submenu(
                order,
                id,
                label,
                vec![
                    MenuItem::leaf(1, "strip", "Strip all", quick(tool, Some("strip"))),
                    MenuItem::leaf(2, "view", "View…", open(tool)),
                ],
            ),
            ToolId::Converter => {
                let mut c: Vec<MenuItem> = convert_targets(kind)
                    .iter()
                    .filter(|ext| converts(ext))
                    .enumerate()
                    .map(|(n, ext)| {
                        let action = format!("to:{ext}");
                        MenuItem::leaf(n + 1, ext, &ext.to_uppercase(), quick(tool, Some(action.as_str())))
                    })
                    .collect();
                c.push(MenuItem::leaf(c.len() + 1, "other", "Other…", open(tool)));
                MenuItem::submenu(order, id, label, c)
            }
            _ => MenuItem::leaf(order, id, label, open(tool)),
        };
        items.push(item);
    }
    items
}

/// Full command line for a menu entry. `%1` is the file Explorer substitutes.
pub fn command_line(exe: &str, launch: &LaunchRequest) -> String {
    let args = launch.to_args(); // ends with "--" and no files
    format!("\"{exe}\" {} \"%1\"", args.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<ToolId> {
        ToolId::ALL.to_vec()
    }

    fn any(_: ToolId) -> bool {
        true
    }

    fn find<'a>(items: &'a [MenuItem], suffix: &str) -> Option<&'a MenuItem> {
        items.iter().find(|i| i.key.ends_with(suffix))
    }

    #[test]
    fn not_ready_tools_are_hidden() {
        let items = build_menu(MediaKind::Image, &all(), &|t| t == ToolId::CropStretch, &|_| true);
        assert!(find(&items, "_upscale").is_none());
        let crop = find(&items, "_crop-stretch").expect("crop & stretch in menu");
        assert!(find(&crop.children, "_half").is_some());
        assert!(find(&crop.children, "_quarter").is_some());
    }

    #[test]
    fn disabled_tools_are_hidden() {
        let items = build_menu(MediaKind::Image, &[ToolId::CropStretch], &any, &|_| true);
        assert_eq!(items.len(), 1);
        assert!(items[0].key.ends_with("_crop-stretch"));
        assert_eq!(items[0].children.len(), 3);
    }

    #[test]
    fn only_tools_for_the_kind() {
        let items = build_menu(MediaKind::Pdf, &all(), &any, &|_| true);
        assert!(find(&items, "_crop-stretch").is_none());
        assert!(find(&items, "_pdf-editor").is_some());
    }

    #[test]
    fn video_crop_stretch_has_no_raster_presets() {
        let items = build_menu(MediaKind::Video, &all(), &any, &|_| true);
        let crop = find(&items, "_crop-stretch").unwrap();
        assert_eq!(crop.children.len(), 1);
    }

    #[test]
    fn convert_offers_only_real_pairs() {
        // A PNG does not convert into PNG; AVIF needs something not at hand.
        let items = build_menu(MediaKind::Image, &all(), &any, &|t| !matches!(t, "png" | "avif"));
        let convert = find(&items, "_converter").unwrap();
        let labels: Vec<_> = convert.children.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["JPG", "WEBP", "ICO", "Other…"]);
        // Keys stay in display order after the gaps.
        assert!(convert.children.windows(2).all(|w| w[0].key < w[1].key));
    }

    #[test]
    fn keys_sort_in_tool_order() {
        let items = build_menu(MediaKind::Image, &all(), &any, &|_| true);
        let keys: Vec<_> = items.iter().map(|i| i.key.clone()).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);
    }

    #[test]
    fn command_line_quotes_exe_and_file() {
        let l = quick(ToolId::CropStretch, Some("half"));
        assert_eq!(
            command_line(r"C:\Program Files\morytools\morytools.exe", &l),
            r#""C:\Program Files\morytools\morytools.exe" --tool crop-stretch --action half --quick -- "%1""#
        );
    }

    #[test]
    fn command_line_round_trips_through_the_launch_parser() {
        let l = quick(ToolId::Converter, Some("to:webp"));
        let cmd = command_line("m.exe", &l).replace("%1", "a.png");
        let args: Vec<String> = cmd.split(' ').skip(1).map(|s| s.trim_matches('"').to_string()).collect();
        let parsed = LaunchRequest::parse(args);
        assert!(parsed.same_intent(&l));
        assert_eq!(parsed.files, vec![std::path::PathBuf::from("a.png")]);
    }
}
