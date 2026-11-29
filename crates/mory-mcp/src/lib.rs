//! `mory-mcp` — the morytools engine as an MCP server (Model Context
//! Protocol) over stdio, built into `morytools.exe`: `morytools.exe mcp`
//! serves it and exits, without opening a window (D-074).
//!
//! JSON-RPC 2.0, one message per line. Hand-rolled on purpose, like
//! morytools' CLI: the surface a tool server needs is small (initialize,
//! tools/list, tools/call, ping, cancel, progress) and a framework would pin
//! us to its async runtime. Nothing but protocol messages may reach stdout.
//!
//! [`clients`] writes the server into the configs of the common agents
//! (Claude Code, Codex, Claude Desktop, Cursor, VS Code, …) for the Settings
//! page's Configure keys.

mod b64;
pub mod clients;
mod extra;
mod general;
mod pitch;
mod preview;
mod repix;
mod schema;
mod server;
mod util;

pub use server::serve;

/// The argument that turns `morytools.exe` into the MCP server.
pub const MCP_ARG: &str = "mcp";
