//! Shared building blocks for morytools.
//!
//! This crate knows nothing about Tauri, windows or pixels. It holds the types
//! every other part agrees on — which tools exist, how a job reports progress
//! and is cancelled, what an error looks like across the IPC boundary, what the
//! settings file contains and how an output file gets its name.
//!
//! Keeping it OS- and UI-agnostic is what lets the same code run from the app,
//! from the CLI and from an Explorer context-menu quick action.

pub mod batch;
pub mod error;
pub mod i18n;
pub mod job;
pub mod launch;
pub mod media;
pub mod naming;
pub mod paths;
pub mod settings;
pub mod tool;

pub use error::{MoryError, MoryResult};
pub use job::{CancelToken, JobContext};
pub use launch::{LaunchRequest, ShellCommand};
pub use media::MediaKind;
pub use tool::{ToolId, ToolInfo, ToolStatus};
