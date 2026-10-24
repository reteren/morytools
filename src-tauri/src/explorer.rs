//! Writing the Explorer right-click menu (docs/SHELL-INTEGRATION.md). Used by
//! the installer hooks (`--register-shell`) and live from Settings.

use std::io;

use mory_core::settings::ShellSettings;

/// Registers the menu for this exe, or removes it when it is switched off.
/// Each extension lists only tools that can process it today.
pub fn apply_explorer_menu(shell: &ShellSettings) -> io::Result<()> {
    if !shell.context_menu {
        return mory_shell::registry::unregister();
    }
    let exe = std::env::current_exe()?;
    // Upscale needs its pack; the menu is rewritten when packs change.
    let packs = mory_sidecar::packs::Packs::new(crate::packs_dir());
    let upscale_ready = packs.is_installed(mory_sidecar::packs::REALESRGAN);
    mory_shell::registry::register(&exe.to_string_lossy(), &shell.tools, &|tool, ext| {
        mory_tools::opens(tool, ext) && (tool != mory_core::ToolId::Upscale || upscale_ready)
    })
}
