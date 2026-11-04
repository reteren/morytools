//! Which lane of the batch queue a file goes into (`mory_core::batch`).

use std::path::Path;

use mory_core::batch::Lane;
use mory_core::{media, ToolId};

use crate::converter;

/// The lane `input` takes through `tool`; `target` is the Converter's target
/// format. Files the tool will refuse still get a lane: they fail fast.
pub fn lane(tool: ToolId, input: &Path, target: Option<&str>) -> Lane {
    let ext = media::extension(input);
    match tool {
        ToolId::Upscale => Lane::Gpu,
        ToolId::RemoveBackground => Lane::Model,
        ToolId::Converter => match target {
            Some(target) => converter_lane(&converter::engine_ids(input, target)),
            None => Lane::Single,
        },
        _ if crate::needs_ffmpeg(&ext) => Lane::Media,
        _ => Lane::Cpu,
    }
}

/// The narrowest lane of the engines a conversion goes through.
fn converter_lane(engines: &[&str]) -> Lane {
    engines.iter().map(|id| engine_lane(id)).max_by_key(|lane| narrowness(*lane)).unwrap_or(Lane::Single)
}

fn engine_lane(id: &str) -> Lane {
    match id {
        // In process, or a small program that runs side by side happily.
        "builtin-image" | "builtin-animation" | "builtin-djvu" | "mupdf" => Lane::Cpu,
        "ffmpeg" => Lane::Media,
        // LibreOffice shares one profile; Calibre, Inkscape, Ghostscript,
        // UniConvertor and pandoc are heavy or untested side by side.
        _ => Lane::Single,
    }
}

fn narrowness(lane: Lane) -> u8 {
    match lane {
        Lane::Cpu => 0,
        Lane::Model | Lane::Media => 1,
        Lane::Gpu | Lane::Single => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_by_tool_and_format() {
        let png = Path::new("a.png");
        let mp4 = Path::new("a.mp4");
        assert_eq!(lane(ToolId::Compress, png, None), Lane::Cpu);
        assert_eq!(lane(ToolId::Compress, mp4, None), Lane::Media);
        assert_eq!(lane(ToolId::Metadata, Path::new("a.mp3"), None), Lane::Media);
        assert_eq!(lane(ToolId::Upscale, png, None), Lane::Gpu);
        assert_eq!(lane(ToolId::RemoveBackground, png, None), Lane::Model);
    }

    #[test]
    fn converter_lanes_follow_the_engines() {
        assert_eq!(lane(ToolId::Converter, Path::new("a.png"), Some("webp")), Lane::Cpu);
        assert_eq!(lane(ToolId::Converter, Path::new("a.mp4"), Some("webm")), Lane::Media);
        assert_eq!(lane(ToolId::Converter, Path::new("a.docx"), Some("pdf")), Lane::Single);
        // Chained through LibreOffice: the narrowest engine decides.
        assert_eq!(lane(ToolId::Converter, Path::new("a.docx"), Some("png")), Lane::Single);
        assert_eq!(lane(ToolId::Converter, Path::new("a.png"), None), Lane::Single);
    }
}
