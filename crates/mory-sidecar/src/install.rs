//! Installing, verifying and removing packs (docs/ARCHITECTURE.md, "Пакеты").
//!
//! A pack lands in `packs\<id>\` with a `pack.json` listing every file and
//! its SHA-256. Two kinds of file install:
//! - a **known upstream release** (the official Real-ESRGAN-ncnn-vulkan zip
//!   from xinntao, the onnxruntime-directml wheel, a model's `.onnx`),
//!   recognised by the SHA-256 of the whole file and laid out by a fixed map
//!   (an archive) or copied to one path (a single file). This is also what
//!   "Download" fetches, while morytools' own release assets are private;
//! - a **morytools pack zip** that carries its own `pack.json`; every listed
//!   file must match its hash.
//!
//! Extraction goes to a temporary sibling folder that replaces the old pack
//! only once everything checked out, so a failed install never leaves half a
//! pack behind.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use mory_core::{JobContext, MoryError, MoryResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::packs::{
    Packs, BIREFNET, CALIBRE, DENO, FFMPEG, GHOSTSCRIPT, INKSCAPE, LIBREOFFICE, MUPDF, ONNXRUNTIME, PANDOC,
    REALESRGAN, SAM2, UNICONVERTOR, YTDLP,
};

pub const MANIFEST: &str = "pack.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackFile {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub files: Vec<PackFile>,
    /// License files inside the pack, relative paths.
    pub licenses: Vec<String>,
    /// Total size of `files` in bytes.
    pub size: u64,
}

/// How an upstream file becomes a pack.
pub enum Layout {
    /// A zip (or wheel): archive entry → path inside the pack, or `None` to skip it.
    Zip(fn(&str) -> Option<String>),
    /// One file copied to this path inside the pack.
    File(&'static str),
    /// A Windows Installer package, unpacked with an administrative install
    /// (`msiexec /a`: no admin rights, nothing registered), then mapped like
    /// a zip.
    Msi(fn(&str) -> Option<String>),
    /// A conda package (`.conda`: a zip of zstd-compressed tars), its tar
    /// entries mapped like a zip's.
    Conda(fn(&str) -> Option<String>),
    /// A tar.xz / tar.gz (macOS): unpacked by the system's `tar`, then mapped
    /// like a zip.
    Tar(fn(&str) -> Option<String>),
    /// A macOS disk image: the app at this path inside it, copied whole
    /// (its signature covers every file) to `<name>.app` in the pack.
    Dmg(&'static str),
}

/// An upstream file we know how to install.
pub struct Source {
    pub id: &'static str,
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub layout: Layout,
    /// License texts we add, since the upstream file carries none.
    pub licenses: &'static [(&'static str, &'static str)],
}

impl Source {
    /// Extension for the downloaded file; `yt-dlp_macos` has none.
    pub fn file_ext(&self) -> &'static str {
        let name = self.url.rsplit('/').next().unwrap_or_default();
        name.rsplit_once('.').map_or("bin", |(_, ext)| ext)
    }
}

/// LibreOffice's administrative image: the program and its data, the fonts
/// it brings (into its own font folder, where it looks for them) and the
/// VC runtime next to soffice.bin; not the help, readmes or the MSI copy.
fn libreoffice_map(entry: &str) -> Option<String> {
    if entry.starts_with("program/") || entry.starts_with("share/") || entry.starts_with("presets/") {
        return Some(entry.to_string());
    }
    if let Some(font) = entry.strip_prefix("Fonts/") {
        return Some(format!("share/fonts/truetype/{font}"));
    }
    if let Some(dll) = entry.strip_prefix("System64/") {
        return (!dll.contains('/')).then(|| format!("program/{dll}"));
    }
    match entry {
        "license.txt" => Some("LICENSE-LibreOffice.txt".into()),
        "NOTICE" => Some("NOTICE-LibreOffice.txt".into()),
        _ => None,
    }
}

/// Calibre's administrative image: everything of the program folder (the
/// small launchers ebook-convert starts as workers, and `app`), its license.
fn calibre_map(entry: &str) -> Option<String> {
    let rest = entry.strip_prefix("PFiles64/Calibre2/")?;
    match rest {
        "LICENSE" => Some("LICENSE-Calibre.txt".into()),
        _ => Some(rest.to_string()),
    }
}

/// Inkscape's administrative image: the program folder as installed.
fn inkscape_map(entry: &str) -> Option<String> {
    let rest = entry.strip_prefix("PFiles64/Inkscape/")?;
    match rest {
        "COPYING" | "LICENSE.txt" => Some("LICENSE-Inkscape.txt".into()),
        _ => Some(rest.to_string()),
    }
}

/// conda-forge's Ghostscript: the programs and their resources, laid out as
/// in the package (`bin` next to `Init`, `Font`… which gs finds from
/// there), without the import libraries; the license from its `info`.
fn ghostscript_map(entry: &str) -> Option<String> {
    if let Some(rest) = entry.strip_prefix("Library/") {
        return (!rest.starts_with("lib/") && !rest.starts_with("include/")).then(|| rest.to_string());
    }
    (entry == "info/licenses/LICENSE").then(|| "LICENSE-Ghostscript.txt".into())
}

/// UniConvertor's headless MSI: the program folder (its own Python 2.7,
/// ImageMagick and Cairo DLLs) as installed.
fn uniconvertor_map(entry: &str) -> Option<String> {
    let rest = entry.strip_prefix("PFiles/UniConvertor-2.0rc5/")?;
    match rest {
        "agpl-3.0.rtf" => Some("LICENSE-UniConvertor.rtf".into()),
        _ => Some(rest.to_string()),
    }
}

/// The pandoc zip: the program and its license texts, not the manual.
fn pandoc_map(entry: &str) -> Option<String> {
    let (_, name) = entry.split_once('/')?;
    match name {
        "pandoc.exe" => Some("bin/pandoc.exe".into()),
        "COPYING.rtf" => Some("LICENSE-pandoc.rtf".into()),
        "COPYRIGHT.txt" => Some("COPYRIGHT-pandoc.txt".into()),
        _ => None,
    }
}

/// Artifex's Windows build: only mutool (no viewers) and the AGPL text.
fn mupdf_map(entry: &str) -> Option<String> {
    let (_, name) = entry.split_once('/')?;
    match name {
        "mutool.exe" => Some("bin/mutool.exe".into()),
        "COPYING.txt" => Some("LICENSE-MuPDF.txt".into()),
        _ => None,
    }
}

fn realesrgan_map(entry: &str) -> Option<String> {
    match entry {
        "realesrgan-ncnn-vulkan.exe" | "vcomp140.dll" => Some(format!("bin/{entry}")),
        e if e.starts_with("models/") && (e.ends_with(".param") || e.ends_with(".bin")) => {
            Some(e.to_string())
        }
        _ => None,
    }
}

/// gyan.dev's essentials build: ffmpeg and ffprobe (no ffplay), with its
/// license and the README that lists the libraries inside.
fn ffmpeg_map(entry: &str) -> Option<String> {
    let (_, name) = entry.split_once('/')?;
    match name {
        "bin/ffmpeg.exe" | "bin/ffprobe.exe" => Some(name.to_string()),
        "LICENSE" => Some("LICENSE-FFmpeg.txt".into()),
        "README.txt" => Some("README-FFmpeg-build.txt".into()),
        _ => None,
    }
}

/// The onnxruntime-directml wheel: the runtime, DirectML and their notices.
fn onnxruntime_map(entry: &str) -> Option<String> {
    let name = entry.strip_prefix("onnxruntime/")?;
    match name {
        "capi/onnxruntime.dll" | "capi/DirectML.dll" | "capi/onnxruntime_providers_shared.dll" => {
            Some(format!("bin/{}", &name["capi/".len()..]))
        }
        "LICENSE" => Some("LICENSE-onnxruntime.txt".into()),
        "ThirdPartyNotices.txt" => Some("ThirdPartyNotices-onnxruntime.txt".into()),
        _ => None,
    }
}

/// SAM 2's zip: the encoder and the decoder.
fn sam2_map(entry: &str) -> Option<String> {
    match entry {
        "sam2_hiera_small.encoder.onnx" => Some("models/encoder.onnx".into()),
        "sam2_hiera_small.decoder.onnx" => Some("models/decoder.onnx".into()),
        _ => None,
    }
}

/// Deno's release zip holds only the program.
fn deno_map(entry: &str) -> Option<String> {
    (entry == "deno.exe").then(|| "bin/deno.exe".into())
}

pub(crate) const YTDLP_LICENSES: &[(&str, &str)] = &[
    ("LICENSE-yt-dlp.txt", include_str!("../licenses/yt-dlp-Unlicense.txt")),
    ("THIRD-PARTY-yt-dlp.txt", include_str!("../licenses/yt-dlp-third-party.txt")),
];

pub(crate) const DENO_LICENSE: &[(&str, &str)] =
    &[("LICENSE-deno.txt", include_str!("../licenses/deno-MIT.txt"))];

const TESSDATA_LICENSE: &[(&str, &str)] =
    &[("LICENSE-tessdata.txt", include_str!("../licenses/tessdata-Apache-2.0.txt"))];

pub(crate) const REALESRGAN_LICENSES: &[(&str, &str)] = &[
    ("LICENSE-Real-ESRGAN.txt", include_str!("../licenses/Real-ESRGAN-BSD-3-Clause.txt")),
    ("LICENSE-realesrgan-ncnn-vulkan.txt", include_str!("../licenses/Real-ESRGAN-ncnn-vulkan-MIT.txt")),
];

/// Windows, and the files every platform shares (`shared`).
const SOURCES: &[Source] = &[
    // Tesseract's "fast" language models (Apache-2.0), pinned to the 4.1.0
    // tag; MuPDF's built-in Tesseract reads them (PDF Editor OCR, D-043).
    Source {
        id: "ocr-eng",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/eng.traineddata",
        sha256: "7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2",
        size: 4_113_088,
        layout: Layout::File("tessdata/eng.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-rus",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/rus.traineddata",
        sha256: "e16e5e036cce1d9ec2b00063cf8b54472625b9e14d893a169e2b0dedeb4df225",
        size: 3_861_738,
        layout: Layout::File("tessdata/rus.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-ukr",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/ukr.traineddata",
        sha256: "d59e53e2bded32f4445f124b4b00240fcac7e8044c003ab822ccb94f0b3db59b",
        size: 3_825_102,
        layout: Layout::File("tessdata/ukr.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-deu",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/deu.traineddata",
        sha256: "19d219bbb6672c869d20a9636c6816a81eb9a71796cb93ebe0cb1530e2cdb22d",
        size: 1_525_436,
        layout: Layout::File("tessdata/deu.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-fra",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/fra.traineddata",
        sha256: "ced037562e8c80c13122dece28dd477d399af80911a28791a66a63ac1e3445ca",
        size: 1_130_365,
        layout: Layout::File("tessdata/fra.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-spa",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/spa.traineddata",
        sha256: "6f2e04d02774a18f01bed44b1111f2cd7f3ba7ac9dc4373cd3f898a40ea6b464",
        size: 2_294_433,
        layout: Layout::File("tessdata/spa.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-ita",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/ita.traineddata",
        sha256: "b8f89e1e785118dac4d51ae042c029a64edb5c3ee42ef73027a6d412748d8827",
        size: 2_701_314,
        layout: Layout::File("tessdata/ita.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-por",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/por.traineddata",
        sha256: "c4932b937207a9514b7514d518b931a99938c02a28a5a5a553f8599ed58b7deb",
        size: 1_982_756,
        layout: Layout::File("tessdata/por.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-pol",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/pol.traineddata",
        sha256: "c4476cdbc0e33d898d32345122b7be1cbf85ace15f920f06c7714756e1ef79b2",
        size: 4_765_518,
        layout: Layout::File("tessdata/pol.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-chi_sim",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/chi_sim.traineddata",
        sha256: "a5fcb6f0db1e1d6d8522f39db4e848f05984669172e584e8d76b6b3141e1f730",
        size: 2_469_156,
        layout: Layout::File("tessdata/chi_sim.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-jpn",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/jpn.traineddata",
        sha256: "1f5de9236d2e85f5fdf4b3c500f2d4926f8d9449f28f5394472d9e8d83b91b4d",
        size: 2_471_260,
        layout: Layout::File("tessdata/jpn.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    Source {
        id: "ocr-kor",
        version: "4.1.0",
        url: "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/kor.traineddata",
        sha256: "6b85e11d9bbf07863b97b3523b1b112844c43e713df8b66418a081fd1060b3b2",
        size: 1_677_415,
        layout: Layout::File("tessdata/kor.traineddata"),
        licenses: TESSDATA_LICENSE,
    },
    // gyan.dev's GPL "essentials" build, mirrored as a pinned GitHub release.
    // 8.0.x on purpose: 8.1+ needs NVENC API 13.1, i.e. an NVIDIA driver ≥ 610
    // (D-029); 8.0 runs NVENC on drivers from 570.
    Source {
        id: FFMPEG,
        version: "8.0.1",
        url: "https://github.com/GyanD/codexffmpeg/releases/download/8.0.1/ffmpeg-8.0.1-essentials_build.zip",
        sha256: "e2aaeaa0fdbc397d4794828086424d4aaa2102cef1fb6874f6ffd29c0b88b673",
        size: 106_259_850,
        layout: Layout::Zip(ffmpeg_map),
        licenses: &[],
    },
    // The first yt-dlp; ytdlp.rs then keeps it up to date (D-087).
    Source {
        id: YTDLP,
        version: "2026.11.23",
        url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp.exe",
        sha256: "622ed48023cac1daa52a3bf3a6ac38f03514de214b5f0fa069389fd0f6d17e5c",
        size: 23_627_865,
        layout: Layout::File("bin/yt-dlp.exe"),
        licenses: YTDLP_LICENSES,
    },
    Source {
        id: DENO,
        version: "2.9.8",
        url: "https://github.com/denoland/deno/releases/download/v2.9.8/deno-x86_64-pc-windows-msvc.zip",
        sha256: "cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf",
        size: 42_917_472,
        layout: Layout::Zip(deno_map),
        licenses: DENO_LICENSE,
    },
    // The Document Foundation's archive keeps every release at a fixed URL;
    // the "stable" folder moves on. 26.2 is the mature branch (D-037).
    Source {
        id: LIBREOFFICE,
        version: "26.2.6",
        url: "https://downloadarchive.documentfoundation.org/libreoffice/old/26.2.6.3/win/x86_64/LibreOffice_26.2.6.3_Win_x86-64.msi",
        sha256: "f9877032fd908beb9c0ddf06df4af5c2e85f419c42e14876c4cce5aae5fb2660",
        size: 373_252_096,
        layout: Layout::Msi(libreoffice_map),
        licenses: &[],
    },
    // Kovid Goyal's official 64-bit MSI from the GitHub release (GPL-3).
    Source {
        id: CALIBRE,
        version: "9.17.0",
        url: "https://github.com/kovidgoyal/calibre/releases/download/v9.17.0/calibre-64bit-9.17.0.msi",
        sha256: "a91ea9b26af6cd057d8b193b86edb66d1535f7c5cb0a106965fa74f8168a6bd5",
        size: 240_201_728,
        layout: Layout::Msi(calibre_map),
        licenses: &[],
    },
    // Inkscape's own x64 MSI (GPL-2+). The plain "-x64.signed.msi" on their
    // server is the ARM64 build; the x64 one carries the "_xMx7DJV" suffix.
    Source {
        id: INKSCAPE,
        version: "1.4.4",
        url: "https://media.inkscape.org/dl/resources/file/inkscape-1.4.4_2026-05-05_dcaf3e7-x64.signed_xMx7DJV.msi",
        sha256: "2fa033e95113ae83d6430b2479e7e63e4266d0632a5b03f99ee3db9360e3b8b8",
        size: 170_323_968,
        layout: Layout::Msi(inkscape_map),
        licenses: &[],
    },
    // Artifex publishes only NSIS installers (need elevation to run); the
    // conda-forge build is the same AGPL Ghostscript in an archive.
    Source {
        id: GHOSTSCRIPT,
        version: "10.08.0",
        url: "https://conda.anaconda.org/conda-forge/win-64/ghostscript-10.08.0-hac47afa_0.conda",
        sha256: "512be9413c58b0ad3a2cd95a63eaea73cbe32d9a6b9170c848bf825694a4adb0",
        size: 19_295_904,
        layout: Layout::Conda(ghostscript_map),
        licenses: &[],
    },
    // The sK1 project's own Windows build (AGPL-3), headless: no GUI.
    Source {
        id: UNICONVERTOR,
        version: "2.0rc5",
        url: "https://downloads.sk1project.net/uc2/MS_Windows/uniconvertor-2.0rc5-win64_headless.msi",
        sha256: "935ead2951f1cf85e220bd9bca498865366fb26e098e39f7ddea9206e8406829",
        size: 29_499_392,
        layout: Layout::Msi(uniconvertor_map),
        licenses: &[],
    },
    Source {
        id: PANDOC,
        version: "3.12.1",
        url: "https://github.com/jgm/pandoc/releases/download/3.12.1/pandoc-3.12.1-windows-x86_64.zip",
        sha256: "6ef431cb20b2c24a0371fc19200dc49d452be54b1b5c9239f3462841ef53e587",
        size: 42_154_914,
        layout: Layout::Zip(pandoc_map),
        licenses: &[],
    },
    Source {
        id: MUPDF,
        version: "1.28.5",
        url: "https://casper.mupdf.com/downloads/archive/mupdf-1.28.5-windows.zip",
        sha256: "13476a53e84f5527983158acb6442c7853b3cdc022f3b24880780dcfba1fcc99",
        size: 94_292_330,
        layout: Layout::Zip(mupdf_map),
        licenses: &[],
    },
    Source {
        id: REALESRGAN,
        version: "20220424",
        url: "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-windows.zip",
        sha256: "abc02804e17982a3be33675e4d471e91ea374e65b70167abc09e31acb412802d",
        size: 45_474_481,
        layout: Layout::Zip(realesrgan_map),
        licenses: REALESRGAN_LICENSES,
    },
    // Microsoft's own build from PyPI: the wheel is a zip holding the plain
    // onnxruntime.dll (C API) next to the DirectML.dll it was built against.
    Source {
        id: ONNXRUNTIME,
        version: "1.24.4",
        url: "https://files.pythonhosted.org/packages/88/ea/33814eb0ec96775eda4c1d30b0d86e91d7d2cd0d84c66d3915aef0e06fa3/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl",
        sha256: "f2ecb68b7b7b259d2ef3112ae760149f9b5a1e7c0fbb73d539da6250a648a614",
        size: 25_111_930,
        layout: Layout::Zip(onnxruntime_map),
        licenses: &[("NOTICE-DirectML.txt", include_str!("../licenses/DirectML-NOTICE.txt"))],
    },
    // BiRefNet (MIT) as converted by onnx-community, pinned to a commit.
    Source {
        id: BIREFNET,
        version: "fp16-534d3c8",
        url: "https://huggingface.co/onnx-community/BiRefNet-ONNX/resolve/534d3c82d3bb8b2f0867db6dfbc3a525b8e42f67/onnx/model_fp16.onnx",
        sha256: "3654c741eb80bd926ada8fed1713b506ccf8d30eb1f6487e87eb9f234f33df09",
        size: 489_666_272,
        layout: Layout::File("models/birefnet.onnx"),
        licenses: &[("LICENSE-BiRefNet.txt", include_str!("../licenses/BiRefNet-MIT.txt"))],
    },
    // SAM 2 Hiera-small (Apache-2.0) as converted by vietanhdev, pinned to a commit.
    Source {
        id: SAM2,
        version: "hiera-small-071f580",
        url: "https://huggingface.co/vietanhdev/segment-anything-2-onnx-models/resolve/071f58077599431edd0e5d2ac52ecca4c78f1cab/sam2_hiera_small.zip",
        sha256: "4ef9047eb7fc7e36041c88a9f968c3c0b1d1640b88ef66d754b7d558a10cee38",
        size: 183_345_019,
        layout: Layout::Zip(sam2_map),
        licenses: &[("LICENSE-SAM2.txt", include_str!("../licenses/SAM2-Apache-2.0.txt"))],
    },
];

/// Models and OCR languages: the same file on every platform.
fn shared(s: &Source) -> bool {
    s.id.starts_with("ocr-") || s.id == BIREFNET || s.id == SAM2
}

/// The packs this platform can install.
pub fn sources() -> impl Iterator<Item = &'static Source> {
    let mac = cfg!(target_os = "macos");
    let extra: &'static [Source] = if mac { crate::sources_mac::SOURCES } else { &[] };
    SOURCES.iter().filter(move |s| !mac || shared(s)).chain(extra)
}

pub fn source(id: &str) -> Option<&'static Source> {
    sources().find(|s| s.id == id)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn pack_err(message: impl Into<String>) -> MoryError {
    MoryError::Other(message.into())
}

/// SHA-256 of a file, streamed.
pub fn sha256_file(path: &Path, ctx: &JobContext) -> MoryResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        ctx.check()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Only plain relative paths: an archive must not write outside the pack.
fn safe_relative(path: &str) -> MoryResult<PathBuf> {
    let p = Path::new(path);
    // `C:` is a drive only on Windows, but no pack needs a colon anywhere.
    let plain = !path.is_empty() && !path.contains(':');
    if plain && p.components().all(|c| matches!(c, Component::Normal(_))) {
        Ok(p.to_path_buf())
    } else {
        Err(pack_err(format!("unsafe path in pack: {path}")))
    }
}

pub fn read_manifest(packs: &Packs, id: &str) -> Option<Manifest> {
    let text = fs::read_to_string(packs.dir(id).join(MANIFEST)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Installs `archive` (an upstream release or a morytools pack zip).
/// Progress runs from `from` to 1.0 so a download can report before it.
pub fn install_zip(packs: &Packs, archive: &Path, ctx: &JobContext, from: f32) -> MoryResult<Manifest> {
    let digest = sha256_file(archive, ctx)?;
    let known = sources().find(|s| s.sha256 == digest);
    if let Some(source @ Source { layout: Layout::File(dest), .. }) = known {
        return install_single(packs, source, dest, archive, &digest, ctx);
    }
    if let Some(source @ Source { layout: Layout::Msi(map), .. }) = known {
        return install_unpacked(packs, source, *map, archive, msiexec_admin, ctx, from);
    }
    if let Some(source @ Source { layout: Layout::Tar(map), .. }) = known {
        return install_unpacked(packs, source, *map, archive, untar, ctx, from);
    }
    if let Some(source @ Source { layout: Layout::Dmg(app), .. }) = known {
        return install_dmg(packs, source, app, archive, ctx, from);
    }
    if let Some(source @ Source { layout: Layout::Conda(map), .. }) = known {
        return install_conda(packs, source, *map, archive, ctx, from);
    }
    let map = match known {
        Some(Source { layout: Layout::Zip(map), .. }) => Some(*map),
        _ => None,
    };
    let mut zip =
        zip::ZipArchive::new(File::open(archive)?).map_err(|e| pack_err(format!("not a zip: {e}")))?;
    let embedded: Option<Manifest> = match zip.by_name(MANIFEST) {
        Ok(mut entry) => {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            Some(serde_json::from_str(&text).map_err(|e| pack_err(format!("bad pack.json: {e}")))?)
        }
        Err(_) => None,
    };
    let (id, version) = match (known, &embedded) {
        (Some(s), _) => (s.id.to_string(), s.version.to_string()),
        (None, Some(m)) => (m.id.clone(), m.version.clone()),
        (None, None) => return Err(pack_err("this archive is not a morytools pack nor a known release")),
    };
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(pack_err(format!("bad pack id: {id}")));
    }

    fs::create_dir_all(packs.root())?;
    let staging = packs.root().join(format!(".install-{id}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let result = (|| -> MoryResult<Manifest> {
        let count = zip.len();
        let mut files = Vec::new();
        for i in 0..count {
            ctx.check()?;
            let mut entry = zip.by_index(i).map_err(|e| pack_err(e.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map_err(|e| pack_err(e.to_string()))?.replace('\\', "/");
            let dest = match map {
                Some(map) => match map(&name) {
                    Some(dest) => dest,
                    None => continue,
                },
                None if name == MANIFEST => continue,
                None => name,
            };
            let rel = safe_relative(&dest)?;
            let path = staging.join(&rel);
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let mut out = File::create(&path)?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 1 << 20];
            loop {
                ctx.check()?;
                let n = entry.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n])?;
            }
            files.push(PackFile { path: dest, sha256: hex(&hasher.finalize()) });
            ctx.progress(from + (1.0 - from) * 0.9 * (i + 1) as f32 / count as f32);
        }
        let mut licenses: Vec<String> = files
            .iter()
            .filter(|f| !f.path.contains('/') && (f.path.ends_with(".txt") || f.path.ends_with(".rtf")))
            .map(|f| f.path.clone())
            .collect();
        if let Some(s) = known {
            for (name, text) in s.licenses {
                fs::write(staging.join(name), text)?;
                licenses.push(name.to_string());
            }
        }
        if let Some(m) = &embedded {
            // Every file the pack promises must be there, byte for byte.
            for want in &m.files {
                let got = files.iter().find(|f| f.path == want.path);
                if got.map(|f| f.sha256.as_str()) != Some(want.sha256.as_str()) {
                    return Err(pack_err(format!("checksum mismatch: {}", want.path)));
                }
            }
            licenses.extend(m.licenses.iter().cloned());
        }
        if files.is_empty() {
            return Err(pack_err("the archive holds no pack files"));
        }
        let size =
            files.iter().map(|f| fs::metadata(staging.join(&f.path)).map(|m| m.len()).unwrap_or(0)).sum();
        let manifest = Manifest { id: id.clone(), version, files, licenses, size };
        fs::write(
            staging.join(MANIFEST),
            serde_json::to_vec_pretty(&manifest).map_err(|e| pack_err(e.to_string()))?,
        )?;
        Ok(manifest)
    })();
    commit(packs, &id, &staging, result, ctx)
}

/// Every file under `dir`, as forward-slash paths relative to it. Links are
/// left out: an app's frameworks link to their own folders.
fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_symlink() {
            continue;
        }
        if path.is_dir() {
            walk(&path, base, out)?;
        } else if let Ok(rel) = path.strip_prefix(base) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

/// A known MSI or tar (already verified by hash): unpacked by `unpack` into a
/// scratch folder, then the mapped files are moved into the pack.
fn install_unpacked(
    packs: &Packs,
    source: &Source,
    map: fn(&str) -> Option<String>,
    archive: &Path,
    unpack: fn(&Path, &Path, &JobContext) -> MoryResult<()>,
    ctx: &JobContext,
    from: f32,
) -> MoryResult<Manifest> {
    fs::create_dir_all(packs.root())?;
    let pid = std::process::id();
    let extract = packs.root().join(format!(".extract-{}-{pid}", source.id));
    let staging = packs.root().join(format!(".install-{}-{pid}", source.id));
    for dir in [&extract, &staging] {
        let _ = fs::remove_dir_all(dir);
        fs::create_dir_all(dir)?;
    }
    let result = (|| -> MoryResult<Manifest> {
        unpack(archive, &extract, ctx)?;
        ctx.progress(from + (1.0 - from) * 0.4);
        let mut entries = Vec::new();
        walk(&extract, &extract, &mut entries)?;
        let mut files = Vec::new();
        let count = entries.len().max(1);
        for (i, name) in entries.iter().enumerate() {
            ctx.check()?;
            let Some(dest) = map(name) else { continue };
            let rel = safe_relative(&dest)?;
            let path = staging.join(&rel);
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::rename(extract.join(name), &path)?;
            files.push(PackFile { sha256: sha256_file(&path, ctx)?, path: dest });
            ctx.progress(from + (1.0 - from) * (0.4 + 0.55 * (i + 1) as f32 / count as f32));
        }
        if files.is_empty() {
            return Err(pack_err("the installer holds no pack files"));
        }
        let mut licenses: Vec<String> = files
            .iter()
            .filter(|f| !f.path.contains('/') && (f.path.ends_with(".txt") || f.path.ends_with(".rtf")))
            .map(|f| f.path.clone())
            .collect();
        for (name, text) in source.licenses {
            fs::write(staging.join(name), text)?;
            licenses.push(name.to_string());
        }
        let size =
            files.iter().map(|f| fs::metadata(staging.join(&f.path)).map(|m| m.len()).unwrap_or(0)).sum();
        let manifest = Manifest {
            id: source.id.to_string(),
            version: source.version.to_string(),
            files,
            licenses,
            size,
        };
        fs::write(
            staging.join(MANIFEST),
            serde_json::to_vec_pretty(&manifest).map_err(|e| pack_err(e.to_string()))?,
        )?;
        Ok(manifest)
    })();
    let _ = fs::remove_dir_all(&extract);
    commit(packs, source.id, &staging, result, ctx)
}

/// A known disk image (already verified by hash): mounted out of sight, its
/// app copied with `ditto`, which keeps links, marks and the signature.
fn install_dmg(
    packs: &Packs,
    source: &Source,
    app: &str,
    image: &Path,
    ctx: &JobContext,
    from: f32,
) -> MoryResult<Manifest> {
    fs::create_dir_all(packs.root())?;
    let pid = std::process::id();
    let mount = packs.root().join(format!(".mount-{}-{pid}", source.id));
    let staging = packs.root().join(format!(".install-{}-{pid}", source.id));
    for dir in [&mount, &staging] {
        let _ = fs::remove_dir_all(dir);
        fs::create_dir_all(dir)?;
    }
    let result = (|| -> MoryResult<Manifest> {
        let name = app.rsplit('/').next().unwrap_or(app);
        let mut attach = std::process::Command::new("hdiutil");
        attach
            .args(["attach", "-readonly", "-nobrowse", "-noautoopen", "-mountpoint"])
            .arg(&mount)
            .arg(image);
        system(attach, ctx)?;
        let mut copy = std::process::Command::new("ditto");
        copy.arg(mount.join(app)).arg(staging.join(name));
        let copied = system(copy, ctx);
        let mut detach = std::process::Command::new("hdiutil");
        detach.args(["detach", "-force"]).arg(&mount);
        if let Err(e) = system(detach, &JobContext::detached()) {
            tracing::warn!("{e}");
        }
        copied?;
        ctx.progress(from + (1.0 - from) * 0.6);
        let mut entries = Vec::new();
        walk(&staging, &staging, &mut entries)?;
        let mut files = Vec::with_capacity(entries.len());
        let mut size = 0;
        for path in entries {
            let file = staging.join(&path);
            size += fs::metadata(&file)?.len();
            files.push(PackFile { sha256: sha256_file(&file, ctx)?, path });
        }
        if files.is_empty() {
            return Err(pack_err("the disk image holds no pack files"));
        }
        let mut licenses = Vec::new();
        for (name, text) in source.licenses {
            fs::write(staging.join(name), text)?;
            licenses.push(name.to_string());
        }
        let manifest = Manifest {
            id: source.id.to_string(),
            version: source.version.to_string(),
            files,
            licenses,
            size,
        };
        fs::write(
            staging.join(MANIFEST),
            serde_json::to_vec_pretty(&manifest).map_err(|e| pack_err(e.to_string()))?,
        )?;
        Ok(manifest)
    })();
    // Not recursive: a mount that would not let go must stay untouched.
    let _ = fs::remove_dir(&mount);
    commit(packs, source.id, &staging, result, ctx)
}

/// Runs a system program to its end; Cancel stops it. Its error text is kept.
/// `Y` on stdin accepts a license an image shows before it mounts.
fn system(mut cmd: std::process::Command, ctx: &JobContext) -> MoryResult<()> {
    use std::process::Stdio;
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| pack_err(format!("{name}: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"Y\n");
    }
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            let mut text = String::new();
            if let Some(mut err) = child.stderr.take() {
                let _ = err.read_to_string(&mut text);
            }
            return Err(pack_err(format!("{name}: {}", text.trim())));
        }
        if ctx.check().is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MoryError::Cancelled);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// A known `.conda` (already verified by hash): every `*.tar.zst` inside is
/// unpacked, entries mapped into the pack.
fn install_conda(
    packs: &Packs,
    source: &Source,
    map: fn(&str) -> Option<String>,
    archive: &Path,
    ctx: &JobContext,
    from: f32,
) -> MoryResult<Manifest> {
    fs::create_dir_all(packs.root())?;
    let staging = packs.root().join(format!(".install-{}-{}", source.id, std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let result = (|| -> MoryResult<Manifest> {
        let mut zip =
            zip::ZipArchive::new(File::open(archive)?).map_err(|e| pack_err(format!("not a .conda: {e}")))?;
        let tars: Vec<String> = zip
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .filter(|n| n.ends_with(".tar.zst"))
            .collect();
        let mut files = Vec::new();
        for (i, name) in tars.iter().enumerate() {
            ctx.check()?;
            let entry = zip.by_name(name).map_err(|e| pack_err(e.to_string()))?;
            let decoder =
                ruzstd::decoding::StreamingDecoder::new(entry).map_err(|e| pack_err(format!("zstd: {e}")))?;
            let mut tar = tar::Archive::new(decoder);
            for item in tar.entries()? {
                ctx.check()?;
                let mut item = item?;
                if !item.header().entry_type().is_file() {
                    continue;
                }
                let path = item.path()?.to_string_lossy().replace('\\', "/");
                let Some(dest) = map(&path) else { continue };
                let target = staging.join(safe_relative(&dest)?);
                if let Some(dir) = target.parent() {
                    fs::create_dir_all(dir)?;
                }
                let mut out = File::create(&target)?;
                let mut hasher = Sha256::new();
                let mut buf = vec![0u8; 1 << 16];
                loop {
                    let n = item.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    out.write_all(&buf[..n])?;
                }
                files.push(PackFile { path: dest, sha256: hex(&hasher.finalize()) });
            }
            ctx.progress(from + (1.0 - from) * 0.95 * (i + 1) as f32 / tars.len().max(1) as f32);
        }
        if files.is_empty() {
            return Err(pack_err("the package holds no pack files"));
        }
        let licenses: Vec<String> = files
            .iter()
            .filter(|f| !f.path.contains('/') && (f.path.ends_with(".txt") || f.path.ends_with(".rtf")))
            .map(|f| f.path.clone())
            .collect();
        let size =
            files.iter().map(|f| fs::metadata(staging.join(&f.path)).map(|m| m.len()).unwrap_or(0)).sum();
        let manifest = Manifest {
            id: source.id.to_string(),
            version: source.version.to_string(),
            files,
            licenses,
            size,
        };
        fs::write(
            staging.join(MANIFEST),
            serde_json::to_vec_pretty(&manifest).map_err(|e| pack_err(e.to_string()))?,
        )?;
        Ok(manifest)
    })();
    commit(packs, source.id, &staging, result, ctx)
}

/// `msiexec /a <msi> /qn TARGETDIR=<dir>`: an administrative install only
/// unpacks the files; it needs no elevation for a folder the user owns.
#[cfg(windows)]
fn msiexec_admin(msi: &Path, target: &Path, ctx: &JobContext) -> MoryResult<()> {
    use std::os::windows::process::CommandExt;
    // msiexec wants backslashes: "C:/x.msi" is "cannot open the package".
    let (msi, target) = (std::path::absolute(msi)?, std::path::absolute(target)?);
    let mut cmd = std::process::Command::new("msiexec");
    cmd.arg("/a").arg(&msi).arg("/qn").raw_arg(format!("TARGETDIR=\"{}\"", target.display()));
    cmd.creation_flags(0x0800_0000); // no console window
    let mut child = cmd.spawn().map_err(|e| pack_err(format!("msiexec: {e}")))?;
    loop {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(pack_err(format!("msiexec failed with {status}")))
            };
        }
        if ctx.check().is_err() {
            let _ = child.kill();
            return Err(MoryError::Cancelled);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

#[cfg(not(windows))]
fn msiexec_admin(_msi: &Path, _target: &Path, _ctx: &JobContext) -> MoryResult<()> {
    Err(pack_err("MSI packs install on Windows only"))
}

/// The system's tar (bsdtar on a Mac) knows every compression itself.
fn untar(archive: &Path, target: &Path, ctx: &JobContext) -> MoryResult<()> {
    ctx.check()?;
    let out = std::process::Command::new("tar").arg("-xf").arg(archive).arg("-C").arg(target).output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(pack_err(format!("tar: {}", String::from_utf8_lossy(&out.stderr).trim())))
    }
}

/// Programs in `bin/` may run; a zip and a plain download carry no such mark.
#[cfg(unix)]
pub(crate) fn mark_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
pub(crate) fn mark_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Swaps a fully checked staging folder in for the pack, or throws it away.
fn commit(
    packs: &Packs,
    id: &str,
    staging: &Path,
    result: MoryResult<Manifest>,
    ctx: &JobContext,
) -> MoryResult<Manifest> {
    let result = result.and_then(|manifest| {
        for file in manifest.files.iter().filter(|f| f.path.starts_with("bin/")) {
            mark_executable(&staging.join(&file.path))?;
        }
        Ok(manifest)
    });
    match result {
        Ok(manifest) => {
            let dest = packs.dir(id);
            if dest.exists() {
                fs::remove_dir_all(&dest)?;
            }
            fs::rename(staging, &dest)?;
            ctx.progress(1.0);
            tracing::info!("pack {id} {} installed", manifest.version);
            Ok(manifest)
        }
        Err(e) => {
            let _ = fs::remove_dir_all(staging);
            Err(e)
        }
    }
}

/// A known single-file release (a model): copied, already verified by hash.
fn install_single(
    packs: &Packs,
    source: &Source,
    dest: &str,
    file: &Path,
    digest: &str,
    ctx: &JobContext,
) -> MoryResult<Manifest> {
    fs::create_dir_all(packs.root())?;
    let staging = packs.root().join(format!(".install-{}-{}", source.id, std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let result = (|| -> MoryResult<Manifest> {
        let path = staging.join(safe_relative(dest)?);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        // A rename would be instant for a download, but "Install from file"
        // must leave the user's file where it is.
        fs::copy(file, &path)?;
        ctx.check()?;
        let mut licenses = Vec::new();
        for (name, text) in source.licenses {
            fs::write(staging.join(name), text)?;
            licenses.push(name.to_string());
        }
        let manifest = Manifest {
            id: source.id.to_string(),
            version: source.version.to_string(),
            files: vec![PackFile { path: dest.to_string(), sha256: digest.to_string() }],
            licenses,
            size: source.size,
        };
        fs::write(
            staging.join(MANIFEST),
            serde_json::to_vec_pretty(&manifest).map_err(|e| pack_err(e.to_string()))?,
        )?;
        Ok(manifest)
    })();
    commit(packs, source.id, &staging, result, ctx)
}

/// Downloads a known source to `dest` (verifying size and SHA-256 as it
/// goes), reporting progress 0.0–`share`.
pub fn download(source: &Source, dest: &Path, ctx: &JobContext, share: f32) -> MoryResult<()> {
    fetch(source.url, source.sha256, source.size, dest, ctx, share)
}

/// Downloads `url` into `dest` and checks it; `size` is only for the progress.
pub(crate) fn fetch(
    url: &str,
    sha256: &str,
    size: u64,
    dest: &Path,
    ctx: &JobContext,
    share: f32,
) -> MoryResult<()> {
    let net = |e: ureq::Error| MoryError::Other(format!("download failed: {e}"));
    let response = ureq::get(url).call().map_err(net)?;
    let mut reader = response.into_body().into_reader();
    let mut out = File::create(dest)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    let result = (|| -> MoryResult<()> {
        loop {
            ctx.check()?;
            let n = reader.read(&mut buf).map_err(|e| MoryError::Other(format!("download failed: {e}")))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            done += n as u64;
            ctx.progress(share * (done as f32 / size.max(1) as f32).min(1.0));
        }
        out.flush()?;
        if hex(&hasher.finalize()) != sha256 {
            return Err(pack_err("the download does not match its checksum"));
        }
        Ok(())
    })();
    if result.is_err() {
        drop(out);
        let _ = fs::remove_file(dest);
    }
    result
}

pub fn remove(packs: &Packs, id: &str) -> MoryResult<()> {
    match fs::remove_dir_all(packs.dir(id)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_with(path: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, data) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    fn sha(data: &[u8]) -> String {
        hex(&Sha256::digest(data))
    }

    #[test]
    fn installs_a_pack_zip_and_checks_hashes() {
        let dir = tempfile::tempdir().unwrap();
        let packs = Packs::new(dir.path().join("packs"));
        let manifest = Manifest {
            id: "demo".into(),
            version: "1".into(),
            files: vec![PackFile { path: "bin/tool.exe".into(), sha256: sha(b"exe") }],
            licenses: vec!["LICENSE".into()],
            size: 3,
        };
        let good = dir.path().join("good.zip");
        let json = serde_json::to_vec(&manifest).unwrap();
        zip_with(&good, &[("pack.json", &json), ("bin/tool.exe", b"exe"), ("LICENSE", b"MIT")]);
        let installed = install_zip(&packs, &good, &JobContext::detached(), 0.0).unwrap();
        assert_eq!(installed.id, "demo");
        assert!(packs.is_installed("demo"));
        assert_eq!(read_manifest(&packs, "demo").unwrap().files.len(), 2);

        let bad = dir.path().join("bad.zip");
        zip_with(&bad, &[("pack.json", &json), ("bin/tool.exe", b"tampered")]);
        assert!(install_zip(&packs, &bad, &JobContext::detached(), 0.0).is_err());
        // The previous good install survives a failed one.
        assert!(packs.dir("demo").join("bin/tool.exe").is_file());
        remove(&packs, "demo").unwrap();
        assert!(!packs.is_installed("demo"));
    }

    #[test]
    fn rejects_unknown_archives_and_escaping_paths() {
        let dir = tempfile::tempdir().unwrap();
        let packs = Packs::new(dir.path().join("packs"));
        let plain = dir.path().join("plain.zip");
        zip_with(&plain, &[("readme.txt", b"hi")]);
        assert!(install_zip(&packs, &plain, &JobContext::detached(), 0.0).is_err());
        assert!(safe_relative("../evil.exe").is_err());
        assert!(safe_relative("C:/evil.exe").is_err());
        assert!(safe_relative("models/x.bin").is_ok());
    }

    #[test]
    fn installs_a_known_single_file() {
        let dir = tempfile::tempdir().unwrap();
        let packs = Packs::new(dir.path().join("packs"));
        let source = Source {
            id: "demo-model",
            version: "1",
            url: "",
            sha256: "",
            size: 5,
            layout: Layout::File("models/demo.onnx"),
            licenses: &[("LICENSE.txt", "MIT")],
        };
        let file = dir.path().join("model.onnx");
        fs::write(&file, b"onnx!").unwrap();
        let m = install_single(
            &packs,
            &source,
            "models/demo.onnx",
            &file,
            &sha(b"onnx!"),
            &JobContext::detached(),
        )
        .unwrap();
        assert_eq!(m.files[0].path, "models/demo.onnx");
        assert_eq!(fs::read(packs.dir("demo-model").join("models/demo.onnx")).unwrap(), b"onnx!");
        assert!(file.is_file(), "the user's file stays");
        assert!(packs.is_installed("demo-model"));
    }

    #[test]
    fn onnxruntime_map_keeps_dlls_and_notices() {
        assert_eq!(
            onnxruntime_map("onnxruntime/capi/onnxruntime.dll").as_deref(),
            Some("bin/onnxruntime.dll")
        );
        assert_eq!(onnxruntime_map("onnxruntime/capi/DirectML.dll").as_deref(), Some("bin/DirectML.dll"));
        assert_eq!(onnxruntime_map("onnxruntime/LICENSE").as_deref(), Some("LICENSE-onnxruntime.txt"));
        assert_eq!(onnxruntime_map("onnxruntime/capi/onnxruntime_pybind11_state.pyd"), None);
        assert_eq!(onnxruntime_map("onnxruntime/datasets/mul_1.onnx"), None);
    }

    #[test]
    fn libreoffice_and_mupdf_maps() {
        assert_eq!(libreoffice_map("program/soffice.com").as_deref(), Some("program/soffice.com"));
        assert_eq!(libreoffice_map("share/registry/main.xcd").as_deref(), Some("share/registry/main.xcd"));
        assert_eq!(
            libreoffice_map("Fonts/Amiri-Bold.ttf").as_deref(),
            Some("share/fonts/truetype/Amiri-Bold.ttf")
        );
        assert_eq!(libreoffice_map("System64/msvcp140.dll").as_deref(), Some("program/msvcp140.dll"));
        assert_eq!(libreoffice_map("license.txt").as_deref(), Some("LICENSE-LibreOffice.txt"));
        assert_eq!(libreoffice_map("help/en-US/text.xhp"), None);
        assert_eq!(libreoffice_map("lo.msi"), None);
        assert_eq!(mupdf_map("mupdf-1.28.5-windows/mutool.exe").as_deref(), Some("bin/mutool.exe"));
        assert_eq!(mupdf_map("mupdf-1.28.5-windows/mupdf-gl.exe"), None);
        assert_eq!(calibre_map("PFiles64/Calibre2/ebook-convert.exe").as_deref(), Some("ebook-convert.exe"));
        assert_eq!(
            calibre_map("PFiles64/Calibre2/app/bin/calibre-parallel.exe").as_deref(),
            Some("app/bin/calibre-parallel.exe")
        );
        assert_eq!(calibre_map("PFiles64/Calibre2/LICENSE").as_deref(), Some("LICENSE-Calibre.txt"));
        assert_eq!(calibre_map("calibre.msi"), None);
        assert_eq!(inkscape_map("PFiles64/Inkscape/bin/inkscape.com").as_deref(), Some("bin/inkscape.com"));
        assert_eq!(ghostscript_map("Library/bin/gsdll64.dll").as_deref(), Some("bin/gsdll64.dll"));
        assert_eq!(ghostscript_map("Library/Init/gs_init.ps").as_deref(), Some("Init/gs_init.ps"));
        assert_eq!(ghostscript_map("Library/lib/gsdll64.lib"), None);
        assert_eq!(ghostscript_map("info/licenses/LICENSE").as_deref(), Some("LICENSE-Ghostscript.txt"));
        assert_eq!(ghostscript_map("info/about.json"), None);
        assert_eq!(
            uniconvertor_map("PFiles/UniConvertor-2.0rc5/uniconvertor.exe").as_deref(),
            Some("uniconvertor.exe")
        );
        assert_eq!(
            uniconvertor_map("PFiles/UniConvertor-2.0rc5/agpl-3.0.rtf").as_deref(),
            Some("LICENSE-UniConvertor.rtf")
        );
        assert_eq!(pandoc_map("pandoc-3.12.1/pandoc.exe").as_deref(), Some("bin/pandoc.exe"));
        assert_eq!(pandoc_map("pandoc-3.12.1/MANUAL.html"), None);
    }

    #[test]
    fn download_extensions_hold_no_folders() {
        for s in SOURCES.iter().chain(crate::sources_mac::SOURCES) {
            assert!(!s.file_ext().contains('/') && !s.file_ext().is_empty(), "{}", s.url);
        }
    }

    #[test]
    fn realesrgan_map_keeps_exe_runtime_and_models() {
        assert_eq!(
            realesrgan_map("realesrgan-ncnn-vulkan.exe").as_deref(),
            Some("bin/realesrgan-ncnn-vulkan.exe")
        );
        assert_eq!(realesrgan_map("vcomp140.dll").as_deref(), Some("bin/vcomp140.dll"));
        assert_eq!(
            realesrgan_map("models/realesrgan-x4plus.bin").as_deref(),
            Some("models/realesrgan-x4plus.bin")
        );
        assert_eq!(realesrgan_map("input.jpg"), None);
        assert_eq!(realesrgan_map("vcomp140d.dll"), None);
    }
}
