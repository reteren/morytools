//! Explorer right-click menu (docs/SHELL-INTEGRATION.md).
//!
//! The menu is described as data by [`build_menu`] and written to the registry
//! by [`registry`]. Keeping the description pure means it is unit-tested on any
//! OS and printable from the CLI (`morytools-cli menu-preview image`), while the
//! Windows-only part is a thin writer.
//!
//! Classic menu (on Windows 11 under "Show more options", or the short menu
//! with the Windows 11 package; D-052, D-055):
//!
//! ```text
//! photo.png ▸ morytools ▸ Open in morytools             (Home, pick a tool yourself)
//!                         ───
//!                         Compress
//!                         Crop & Stretch                 (opens the app)
//!                         Convert to ▸ every target, a line between groups · Other…
//!                         Upscale ▸ x2 · x4 · Open in morytools…
//!                         Remove background
//!                         Create ICO ▸ Default sizes · Open in morytools…
//!                         Metadata ▸ Strip all · View…
//! ```
//!
//! Only tools that are enabled in Settings *and* implemented (`ready`) are
//! written, so the menu never offers something that does nothing.
//!
//! A registry cascade keeps only 16 entries in its *whole* tree (2.3.5: the
//! author saw Compress, Crop, Convert, Images and 12 formats, and no
//! Upscale). So the tree is data under [`registry::DATA_PATH`], shown by
//! `morytools_shell.dll` as an `IContextMenu` handler (no such limit),
//! so all of it shows (D-055).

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
    /// A line above this entry (a new group of "Convert to").
    pub separator_before: bool,
}

impl MenuItem {
    fn leaf(order: usize, id: &str, label: &str, launch: LaunchRequest) -> MenuItem {
        MenuItem {
            key: format!("{order:02}_{id}"),
            label: label.to_string(),
            launch: Some(launch),
            children: Vec::new(),
            separator_before: false,
        }
    }

    fn submenu(order: usize, id: &str, label: &str, children: Vec<MenuItem>) -> MenuItem {
        MenuItem {
            key: format!("{order:02}_{id}"),
            label: label.to_string(),
            launch: None,
            children,
            separator_before: false,
        }
    }
}

fn open(tool: ToolId) -> LaunchRequest {
    LaunchRequest { tool: Some(tool), ..Default::default() }
}

/// The window on Home with the files: the user picks the tool.
fn home() -> LaunchRequest {
    LaunchRequest { action: Some(HOME_ACTION.to_string()), ..Default::default() }
}

/// `--action home` without `--tool`: show Home with the files waiting there.
pub const HOME_ACTION: &str = "home";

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
        ToolId::FontMaker => "Font Maker",
        ToolId::Repix => "Repix",
        ToolId::Downloader => "Downloader",
    }
}

/// A format a file converts into today, and its group (`converter::formats`):
/// "image", "document", "sheet", "slides", "ebook", "vector", "video",
/// "audio", "frames".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertTarget {
    pub format: String,
    pub group: String,
}

impl ConvertTarget {
    pub fn new(format: &str, group: &str) -> ConvertTarget {
        ConvertTarget { format: format.to_string(), group: group.to_string() }
    }
}

/// "Convert to ▸": every target this file converts into today (2.3.4, the
/// author: all of them), in the converter's order, straight in the submenu
/// (2.3.5, the author: no "Images ▸" step), a line between groups, then
/// "Other…".
fn convert_menu(targets: &[ConvertTarget]) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = targets
        .iter()
        .enumerate()
        .map(|(n, t)| {
            let action = format!("to:{}", t.format);
            let mut item = MenuItem::leaf(
                n + 1,
                &t.format,
                &t.format.to_uppercase(),
                quick(ToolId::Converter, Some(action.as_str())),
            );
            item.separator_before = n > 0 && targets[n - 1].group != t.group;
            item
        })
        .collect();
    let mut other = MenuItem::leaf(items.len() + 1, "other", "Other…", open(ToolId::Converter));
    other.separator_before = !items.is_empty();
    items.push(other);
    items
}

/// Items of the `morytools ▸` submenu for one file kind.
///
/// `enabled`: tools ticked in Settings → Explorer menu.
/// `ready`: whether a tool can process this file type today.
/// `targets`: what the file converts into today (an engine makes the pair
/// and its packs are installed), in the converter's order.
pub fn build_menu(
    kind: MediaKind,
    enabled: &[ToolId],
    ready: &dyn Fn(ToolId) -> bool,
    targets: &[ConvertTarget],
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
            // Opens the app right away (2.3.4, the author): no presets.
            ToolId::CropStretch => MenuItem::leaf(order, id, label, open(tool)),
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
            ToolId::Converter => MenuItem::submenu(order, id, label, convert_menu(targets)),
            _ => MenuItem::leaf(order, id, label, open(tool)),
        };
        items.push(item);
    }
    // The "morytools" entry itself cannot be clicked: an entry with a submenu
    // only opens it, in the classic menu and in Windows 11's alike. So the
    // first entry inside does what clicking it would (3.0.6, author): the
    // window on Home with the files, to pick the tool there.
    if let Some(first) = items.first_mut() {
        first.separator_before = true;
        items.insert(0, MenuItem::leaf(0, "home", "Open in morytools", home()));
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

    fn image_targets() -> Vec<ConvertTarget> {
        ["jpg", "webp", "avif", "ico"].iter().map(|f| ConvertTarget::new(f, "image")).collect()
    }

    fn find<'a>(items: &'a [MenuItem], suffix: &str) -> Option<&'a MenuItem> {
        items.iter().find(|i| i.key.ends_with(suffix))
    }

    #[test]
    fn not_ready_tools_are_hidden() {
        let items = build_menu(MediaKind::Image, &all(), &|t| t == ToolId::CropStretch, &image_targets());
        assert!(find(&items, "_upscale").is_none());
        assert!(find(&items, "_crop-stretch").is_some());
    }

    #[test]
    fn disabled_tools_are_hidden() {
        let items = build_menu(MediaKind::Image, &[ToolId::CropStretch], &any, &image_targets());
        assert_eq!(items.len(), 2);
        assert!(items[1].key.ends_with("_crop-stretch"));
    }

    #[test]
    fn first_entry_opens_home_with_a_line_below() {
        let items = build_menu(MediaKind::Image, &all(), &any, &image_targets());
        assert_eq!(items[0].key, "00_home");
        let launch = items[0].launch.as_ref().unwrap();
        assert_eq!((launch.tool, launch.action.as_deref(), launch.quick), (None, Some(HOME_ACTION), false));
        assert!(!items[0].separator_before && items[1].separator_before);
        assert_eq!(
            command_line(r"C:\m\morytools.exe", launch),
            r#""C:\m\morytools.exe" --action home -- "%1""#
        );
        // Nothing to offer, no entry of its own either.
        assert!(build_menu(MediaKind::Image, &[], &any, &image_targets()).is_empty());
    }

    #[test]
    fn crop_stretch_opens_the_app() {
        let items = build_menu(MediaKind::Image, &all(), &any, &image_targets());
        let crop = find(&items, "_crop-stretch").unwrap();
        assert!(crop.children.is_empty());
        let launch = crop.launch.as_ref().unwrap();
        assert_eq!(launch.tool, Some(ToolId::CropStretch));
        assert!(!launch.quick);
    }

    #[test]
    fn only_tools_for_the_kind() {
        let items = build_menu(MediaKind::Pdf, &all(), &any, &image_targets());
        assert!(find(&items, "_crop-stretch").is_none());
        assert!(find(&items, "_pdf-editor").is_some());
    }

    #[test]
    fn convert_offers_every_target_in_order() {
        let targets = [
            ConvertTarget::new("jpg", "image"),
            ConvertTarget::new("webp", "image"),
            ConvertTarget::new("ico", "image"),
        ];
        let items = build_menu(MediaKind::Image, &all(), &any, &targets);
        let convert = find(&items, "_converter").unwrap();
        let labels: Vec<_> = convert.children.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["JPG", "WEBP", "ICO", "Other…"]);
        assert!(convert.children.windows(2).all(|w| w[0].key < w[1].key));
    }

    #[test]
    fn many_targets_stay_flat_with_lines_between_groups() {
        let mut targets: Vec<ConvertTarget> =
            ["jpg", "webp", "avif", "gif", "bmp", "tiff", "tga", "ico", "cur", "dds", "hdr", "qoi"]
                .iter()
                .map(|f| ConvertTarget::new(f, "image"))
                .collect();
        targets.extend(["pdf"].map(|f| ConvertTarget::new(f, "document")));
        targets.extend(["svg", "eps"].map(|f| ConvertTarget::new(f, "vector")));
        let items = build_menu(MediaKind::Image, &all(), &any, &targets);
        let convert = find(&items, "_converter").unwrap();
        assert_eq!(convert.children.len(), targets.len() + 1);
        assert!(convert.children.iter().all(|c| c.children.is_empty()));
        let lines: Vec<_> =
            convert.children.iter().filter(|c| c.separator_before).map(|c| c.label.as_str()).collect();
        assert_eq!(lines, ["PDF", "SVG", "Other…"]);
        assert!(convert.children.windows(2).all(|w| w[0].key < w[1].key));
    }

    #[test]
    fn keys_sort_in_tool_order() {
        let items = build_menu(MediaKind::Image, &all(), &any, &image_targets());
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
