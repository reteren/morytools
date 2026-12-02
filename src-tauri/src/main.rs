// No console window in release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    // `morytools.exe mcp`: the MCP server over stdio for AI agents (D-074).
    // Decided before Tauri starts, so no window, no single-instance hand-off
    // and nothing but protocol messages on stdout.
    if std::env::args().nth(1).as_deref() == Some(mory_mcp::MCP_ARG) {
        mory_mcp::serve();
        return;
    }
    morytools_lib::run()
}
