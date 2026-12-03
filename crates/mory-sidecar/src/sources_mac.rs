//! The packs' upstream files for macOS (Apple Silicon), next to the Windows
//! ones in `install.rs`. Models and OCR languages are the same files on both.
//! A pack with no entry here is not offered on a Mac.

use crate::install::{Layout, Source, DENO_LICENSE, REALESRGAN_LICENSES, YTDLP_LICENSES};
use crate::packs::{
    CALIBRE, DENO, FFMPEG, GHOSTSCRIPT, INKSCAPE, LIBREOFFICE, MUPDF, ONNXRUNTIME, PANDOC, REALESRGAN, YTDLP,
};

const GPL3: &str = include_str!("../../../LICENSE");

fn realesrgan_map(entry: &str) -> Option<String> {
    match entry {
        "realesrgan-ncnn-vulkan" => Some(format!("bin/{entry}")),
        e if e.starts_with("models/") && (e.ends_with(".param") || e.ends_with(".bin")) => Some(e.into()),
        _ => None,
    }
}

fn deno_map(entry: &str) -> Option<String> {
    (entry == "deno").then(|| "bin/deno".into())
}

fn pandoc_map(entry: &str) -> Option<String> {
    (entry.split_once('/')?.1 == "bin/pandoc").then(|| "bin/pandoc".into())
}

fn ffmpeg_map(entry: &str) -> Option<String> {
    matches!(entry, "ffmpeg" | "ffprobe").then(|| format!("bin/{entry}"))
}

fn onnxruntime_map(entry: &str) -> Option<String> {
    match entry.strip_prefix("onnxruntime/")? {
        "capi/libonnxruntime.1.24.4.dylib" => Some("bin/libonnxruntime.dylib".into()),
        "LICENSE" => Some("LICENSE-onnxruntime.txt".into()),
        "ThirdPartyNotices.txt" => Some("ThirdPartyNotices-onnxruntime.txt".into()),
        _ => None,
    }
}

/// conda-forge's Ghostscript: one program with its resources inside.
fn ghostscript_map(entry: &str) -> Option<String> {
    match entry {
        "bin/gs" => Some(entry.into()),
        "info/licenses/LICENSE" => Some("LICENSE-Ghostscript.txt".into()),
        _ => None,
    }
}

/// Our own pack zip, already laid out (its pack.json is checked too).
fn mupdf_map(entry: &str) -> Option<String> {
    matches!(entry, "bin/mutool" | "LICENSE-MuPDF.txt").then(|| entry.into())
}

pub const SOURCES: &[Source] = &[
    // Universal binaries (x86_64 + arm64), with the models.
    Source {
        id: REALESRGAN,
        version: "20220424",
        url: "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-macos.zip",
        sha256: "e0ad05580abfeb25f8d8fb55aaf7bedf552c375b5b4d9bd3c8d59764d2cc333a",
        size: 51_817_124,
        layout: Layout::Zip(realesrgan_map),
        licenses: REALESRGAN_LICENSES,
    },
    // Jellyfin's portable GPL build: no libraries outside macOS itself,
    // VideoToolbox included. FFmpeg's own site has no macOS builds.
    Source {
        id: FFMPEG,
        version: "8.1.3",
        url: "https://github.com/jellyfin/jellyfin-ffmpeg/releases/download/v8.1.3-2/jellyfin-ffmpeg_8.1.3-2_portable_macarm64-gpl.tar.xz",
        sha256: "d898cc819e7c4e9219d6410ddbdaada0838f14bec6ff89e283639915394cb43f",
        size: 32_904_768,
        layout: Layout::Tar(ffmpeg_map),
        licenses: &[("LICENSE-FFmpeg.txt", GPL3)],
    },
    Source {
        id: YTDLP,
        version: "2026.11.23",
        url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp_macos",
        sha256: "57654854886d0398a798895aadf5173e2749fbb5e249b9f3728022ab376e11fb",
        size: 37_478_576,
        layout: Layout::File("bin/yt-dlp"),
        licenses: YTDLP_LICENSES,
    },
    Source {
        id: DENO,
        version: "2.9.8",
        url: "https://github.com/denoland/deno/releases/download/v2.9.8/deno-aarch64-apple-darwin.zip",
        sha256: "9f0bf660393da2eaff044cdc7444cb08c73f235849b61d224d825a194ce7c98e",
        size: 38_770_795,
        layout: Layout::Zip(deno_map),
        licenses: DENO_LICENSE,
    },
    // Their macOS zip carries no license text (GPL-2.0-or-later).
    Source {
        id: PANDOC,
        version: "3.12.1",
        url: "https://github.com/jgm/pandoc/releases/download/3.12.1/pandoc-3.12.1-arm64-macOS.zip",
        sha256: "c2146cf33a583f3ac93eccddf1bb662371d5cfcce1aad1c87ad860cca1435d46",
        size: 42_313_957,
        layout: Layout::Zip(pandoc_map),
        licenses: &[("LICENSE-pandoc.txt", GPL3)],
    },
    // The PyPI wheel; built for macOS 14 and later.
    Source {
        id: ONNXRUNTIME,
        version: "1.24.4",
        url: "https://files.pythonhosted.org/packages/d7/38/31db1b232b4ba960065a90c1506ad7a56995cd8482033184e97fadca17cc/onnxruntime-1.24.4-cp312-cp312-macosx_14_0_arm64.whl",
        sha256: "cad1c2b3f455c55678ab2a8caa51fb420c25e6e3cf10f4c23653cdabedc8de78",
        size: 17_341_875,
        layout: Layout::Zip(onnxruntime_map),
        licenses: &[],
    },
    // Built by tools/build-mupdf-mac.sh: nobody publishes a mutool for a Mac
    // that stands on its own (D-117).
    Source {
        id: MUPDF,
        version: "1.28.5",
        url: "https://github.com/reteren/morytools/releases/download/mupdf-mac-1.28.5/mupdf-1.28.5.zip",
        sha256: "2d3917a034ba7f20756b68196529a26bc8347e29ab6e5a48e383529d6a17b709",
        size: 31_630_521,
        layout: Layout::Zip(mupdf_map),
        licenses: &[],
    },
    // Needs macOS 14.5. No libraries outside macOS itself.
    Source {
        id: GHOSTSCRIPT,
        version: "10.08.0",
        url: "https://conda.anaconda.org/conda-forge/osx-arm64/ghostscript-10.08.0-h61c1aad_0.conda",
        sha256: "2ca00e06d29b124d859c7690d892a7a122b7e87f45d455e8d6a85cf4f7916d1a",
        size: 60_199_716,
        layout: Layout::Conda(ghostscript_map),
        licenses: &[],
    },
    // Its license texts are inside the app (Contents/Resources/LICENSE).
    Source {
        id: LIBREOFFICE,
        version: "26.2.6",
        url: "https://downloadarchive.documentfoundation.org/libreoffice/old/26.2.6.3/mac/aarch64/LibreOffice_26.2.6.3_MacOS_aarch64.dmg",
        sha256: "94bb3248df074c225490a8a6d1d9dc87c7d6783dbb7a8e9f0d0c3d94348552af",
        size: 297_798_926,
        layout: Layout::Dmg("LibreOffice.app"),
        licenses: &[],
    },
    // Needs macOS 14. GitHub has only the Windows and Linux files.
    Source {
        id: CALIBRE,
        version: "9.17.0",
        url: "https://download.calibre-ebook.com/9.17.0/calibre-9.17.0.dmg",
        sha256: "fdab4bd1400996c381845b7a95026f96bd9f68bfec68cf3d49afd458b4717842",
        size: 357_816_630,
        layout: Layout::Dmg("calibre.app"),
        licenses: &[("LICENSE-Calibre.txt", GPL3)],
    },
    Source {
        id: INKSCAPE,
        version: "1.4.4",
        url: "https://media.inkscape.org/dl/resources/file/Inkscape-1.4.4_arm64.dmg",
        sha256: "eacca94ab01e59467cdd5452a2867c3734450f9a4cfb3346956cc9b07f34f3f1",
        size: 156_920_591,
        layout: Layout::Dmg("Inkscape.app"),
        licenses: &[("LICENSE-Inkscape.txt", GPL3)],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_take_the_programs() {
        assert_eq!(realesrgan_map("realesrgan-ncnn-vulkan").as_deref(), Some("bin/realesrgan-ncnn-vulkan"));
        assert_eq!(realesrgan_map("input.jpg"), None);
        assert_eq!(pandoc_map("pandoc-3.12.1-arm64/bin/pandoc").as_deref(), Some("bin/pandoc"));
        assert_eq!(pandoc_map("pandoc-3.12.1-arm64/bin/pandoc-lua"), None);
        assert_eq!(ffmpeg_map("ffprobe").as_deref(), Some("bin/ffprobe"));
        assert_eq!(
            onnxruntime_map("onnxruntime/capi/libonnxruntime.1.24.4.dylib").as_deref(),
            Some("bin/libonnxruntime.dylib")
        );
    }
}
