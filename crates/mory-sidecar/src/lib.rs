//! External programs ("sidecars") live in packs and run as child processes.
//!
//! Why processes and not linked libraries (docs/DECISIONS.md D-003): the heavy
//! engines are huge, several are GPL/AGPL, and a crash in a codec must not take
//! the app down. Upscayl works the same way: its UI spawns `upscayl-bin` and
//! reads `"12.50%"` lines from stderr (docs/tools/upscale.md).
//!
//! This crate only knows how to start a program, turn its output into progress
//! and kill it on cancel. Which arguments to pass is each tool's business.

pub mod install;
pub mod packs;
pub mod progress;
pub mod runner;
mod sources_mac;
pub mod ytdlp;

pub use runner::{run, RunOutput, Stream};
