//! Every tool lives in its own module and follows the same shape:
//!
//! * a `Params` struct (serde, camelCase) — exactly what the UI sends;
//! * a pure function `run(input, output, &params, &JobContext) -> MoryResult<Outcome>`;
//! * no knowledge of where the output ends up: the app writes into the staging
//!   folder and moves the file on Save (docs/ARCHITECTURE.md, "Поток данных").
//!
//! The spec for each tool is `docs/tools/<id>.md`. Modules appear here when
//! their phase starts (ROADMAP.md); `registry()` reports what exists.

pub mod clipboard_image;
pub mod crop_stretch;
pub mod imageio;
pub mod pixel_art;
pub mod resize;

use mory_core::{ToolId, ToolInfo, ToolStatus};

/// What the app shows on the home grid. Keep `phase` in sync with ROADMAP.md.
pub fn registry() -> Vec<ToolInfo> {
    use ToolId::*;
    let entry = |id, status, phase| ToolInfo { id, status, phase };
    vec![
        entry(Resize, ToolStatus::Preview, 1),
        entry(CropStretch, ToolStatus::Preview, 2),
        entry(Compress, ToolStatus::Planned, 3),
        entry(TextureRipper, ToolStatus::Planned, 5),
        entry(Upscale, ToolStatus::Planned, 6),
        entry(RemoveBackground, ToolStatus::Planned, 7),
        entry(IcoGenerator, ToolStatus::Planned, 9),
        entry(Metadata, ToolStatus::Planned, 9),
        entry(ColorPicker, ToolStatus::Planned, 9),
        entry(SpriteSheet, ToolStatus::Planned, 9),
        entry(Converter, ToolStatus::Planned, 10),
        entry(PdfEditor, ToolStatus::Planned, 11),
        entry(Editor, ToolStatus::Planned, 14),
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn registry_lists_every_tool_once() {
        let reg = super::registry();
        assert_eq!(reg.len(), mory_core::ToolId::ALL.len());
        for t in mory_core::ToolId::ALL {
            assert_eq!(reg.iter().filter(|e| e.id == t).count(), 1, "{t:?}");
        }
    }
}
