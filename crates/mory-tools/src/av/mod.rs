//! Video and audio through the FFmpeg pack (Phase 8, ROADMAP.md): the
//! sidecar does the decoding and encoding, these modules build its command
//! lines and read its answers.

pub mod compress;
pub mod crop_stretch;
pub mod frame;
pub mod loops;
pub mod probe;

pub use compress::AvOptions;
pub use frame::frame;
pub use probe::{probe, AudioStream, MediaInfo, VideoStream};
