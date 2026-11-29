//! The one error type that crosses every boundary: tool → app → IPC → UI.
//!
//! Each variant has a stable `code()`. The UI translates by code
//! (`error.<code>` in `en.json`), so a message is never English-only just
//! because it was born in Rust.

use serde::Serialize;

use crate::tool::ToolId;

#[derive(Debug, thiserror::Error)]
pub enum MoryError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    #[error("image: {0}")]
    Image(String),

    #[error("unsupported file type: .{0}")]
    Unsupported(String),

    #[error("invalid parameters: {0}")]
    InvalidParams(String),

    #[error("crop rectangle must have a nonzero width and height")]
    CropEmpty,

    #[error("crop rectangle is outside the image")]
    CropOutOfBounds,

    /// Compress produced a file that is not smaller than the input. Nothing is
    /// written; the user sees why (docs/tools/compress.md, "Q3").
    #[error("the file is already optimal: compressing it would not make it smaller")]
    NoGain,

    #[error("cancelled")]
    Cancelled,

    /// An external program (FFmpeg, Real-ESRGAN, ...) failed or is missing.
    #[error("{tool}: {message}")]
    Sidecar { tool: String, message: String },

    /// A pack (FFmpeg, models, ...) the operation needs is not installed.
    #[error("the '{0}' pack is not installed")]
    PackMissing(String),

    /// Windows has no codec for the format (HEIC, AVIF are Store extensions).
    #[error("no Windows codec for .{0}")]
    CodecMissing(String),

    #[error("{0:?} is not implemented yet")]
    NotImplemented(ToolId),

    /// A password-protected PDF and no password, or a wrong one.
    #[error("wrong or missing password")]
    WrongPassword,

    /// Settings → Privacy → Allow network is off.
    #[error("network is off in Settings → Privacy")]
    NetworkOff,

    /// Downloader: not a link to one YouTube, TikTok, Instagram or Facebook video.
    #[error("not a video link: {0}")]
    DownloadLink(String),

    /// Downloader: the video is private, removed or blocked here.
    #[error("{0}")]
    DownloadUnavailable(String),

    /// Downloader: the site wants an account or a "not a bot" check.
    #[error("{0}")]
    DownloadLogin(String),

    /// Downloader: Sound only for a video that has no sound at all.
    #[error("{0}")]
    DownloadNoSound(String),

    /// Downloader: no connection to the site.
    #[error("{0}")]
    DownloadOffline(String),

    /// Downloader: yt-dlp failed in any other way.
    #[error("{0}")]
    Download(String),

    /// Updates: no connection to the place the releases are published at.
    #[error("{0}")]
    UpdateOffline(String),

    /// Updates: there is no release there, or it cannot be read.
    #[error("{0}")]
    UpdateServer(String),

    /// Updates: the downloaded file is not signed with the author's key, or
    /// is signed as another version. It is thrown away.
    #[error("{0}")]
    UpdateSignature(String),

    /// Updates: this copy was not put here by the installer (a build folder,
    /// a copied exe), so there is nothing to update in place.
    #[error("this copy was not installed")]
    UpdateNotInstalled,

    /// Updates: other jobs are running and the restart would stop them.
    #[error("other work is still running")]
    UpdateBusy,

    #[error("{0}")]
    Other(String),
}

impl MoryError {
    /// Stable, translatable identifier. Never rename one: the locale files and
    /// any saved logs refer to it.
    pub fn code(&self) -> &'static str {
        match self {
            MoryError::Io(_) => "io",
            MoryError::Image(_) => "image",
            MoryError::Unsupported(_) => "unsupported",
            MoryError::InvalidParams(_) => "invalidParams",
            MoryError::CropEmpty => "cropEmpty",
            MoryError::CropOutOfBounds => "cropOutOfBounds",
            MoryError::NoGain => "noGain",
            MoryError::Cancelled => "cancelled",
            MoryError::Sidecar { .. } => "sidecar",
            MoryError::PackMissing(_) => "packMissing",
            MoryError::CodecMissing(_) => "codecMissing",
            MoryError::NotImplemented(_) => "notImplemented",
            MoryError::WrongPassword => "wrongPassword",
            MoryError::NetworkOff => "networkOff",
            MoryError::DownloadLink(_) => "downloadLink",
            MoryError::DownloadUnavailable(_) => "downloadUnavailable",
            MoryError::DownloadLogin(_) => "downloadLogin",
            MoryError::DownloadNoSound(_) => "downloadNoSound",
            MoryError::DownloadOffline(_) => "downloadOffline",
            MoryError::Download(_) => "download",
            MoryError::UpdateOffline(_) => "updateOffline",
            MoryError::UpdateServer(_) => "updateServer",
            MoryError::UpdateSignature(_) => "updateSignature",
            MoryError::UpdateNotInstalled => "updateNotInstalled",
            MoryError::UpdateBusy => "updateBusy",
            MoryError::Other(_) => "other",
        }
    }
}

pub type MoryResult<T> = Result<T, MoryError>;

/// Errors cross the IPC boundary as `{ code, message }`: `code` picks the
/// translated text, `message` is the English detail for logs and tooltips.
impl Serialize for MoryError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("MoryError", 2)?;
        st.serialize_field("code", self.code())?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_as_code_and_message() {
        let json = serde_json::to_string(&MoryError::NoGain).unwrap();
        assert!(json.contains(r#""code":"noGain""#), "{json}");
        assert!(json.contains("already optimal"), "{json}");
    }
}
