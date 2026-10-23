//! Where packs live and how a tool finds its executable.
//!
//! Layout (docs/ARCHITECTURE.md, "Пакеты"):
//!
//! ```text
//! %LOCALAPPDATA%\morytools\packs\
//!   ffmpeg\        pack.json  bin\ffmpeg.exe  bin\ffprobe.exe  LICENSE*
//!   realesrgan\    pack.json  bin\realesrgan-ncnn-vulkan.exe  models\*.param|*.bin
//!   ...
//! ```
//!
//! Download/verify/install is Phase 6 work; this module is the read side every
//! tool needs from day one.

use std::path::{Path, PathBuf};

use mory_core::{MoryError, MoryResult};

/// Known packs. The id is the folder name and the release-asset prefix.
pub const FFMPEG: &str = "ffmpeg";
pub const REALESRGAN: &str = "realesrgan";
pub const GIFSICLE: &str = "gifsicle";
pub const REMBG_MODELS: &str = "remove-bg-models";

#[derive(Debug, Clone)]
pub struct Packs {
    root: PathBuf,
}

impl Packs {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn dir(&self, pack: &str) -> PathBuf {
        self.root.join(pack)
    }

    pub fn is_installed(&self, pack: &str) -> bool {
        self.dir(pack).join("pack.json").is_file()
    }

    /// `packs\<pack>\bin\<exe>.exe`, or `PackMissing`.
    pub fn exe(&self, pack: &str, exe: &str) -> MoryResult<PathBuf> {
        let file = if cfg!(windows) { format!("{exe}.exe") } else { exe.to_string() };
        let path = self.dir(pack).join("bin").join(file);
        if path.is_file() {
            Ok(path)
        } else {
            Err(MoryError::PackMissing(pack.to_string()))
        }
    }

    pub fn ffmpeg(&self) -> MoryResult<PathBuf> {
        self.exe(FFMPEG, "ffmpeg")
    }

    pub fn ffprobe(&self) -> MoryResult<PathBuf> {
        self.exe(FFMPEG, "ffprobe")
    }

    pub fn realesrgan(&self) -> MoryResult<PathBuf> {
        self.exe(REALESRGAN, "realesrgan-ncnn-vulkan")
    }
}
