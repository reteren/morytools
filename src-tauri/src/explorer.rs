//! Writing the Explorer right-click menu (docs/SHELL-INTEGRATION.md). Used by
//! the installer hooks (`--register-shell`) and live from Settings.

use std::io;

use mory_core::i18n::Texts;
use mory_core::settings::ShellSettings;

/// Registers the menu for this exe, or removes it when it is switched off.
/// Each extension lists only tools that can process it today. `language`:
/// the `general.language` setting; the labels are written in it.
pub fn apply_explorer_menu(shell: &ShellSettings, language: &str) -> io::Result<()> {
    let result = write_menu(shell, &crate::system_language::texts(language));
    associations_changed();
    result
}

/// At start: takes PSD, PSB and `.mtproj` back from a program that took them
/// since (a Photoshop update), while the Explorer menu is on (D-097).
pub fn reclaim_file_types(shell: &ShellSettings) {
    if !shell.context_menu {
        return;
    }
    match mory_shell::registry::reclaim_file_types() {
        Ok(true) => {
            tracing::info!("file types taken back");
            associations_changed();
        }
        Ok(false) => {}
        Err(e) => tracing::warn!("file types not taken back: {e}"),
    }
}

/// The file types' icons and owners change with the menu: Explorer redraws
/// them now, not at the next sign-in.
fn associations_changed() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

fn write_menu(shell: &ShellSettings, texts: &Texts) -> io::Result<()> {
    if !shell.context_menu {
        return mory_shell::registry::unregister();
    }
    let exe = std::env::current_exe()?;
    // Upscale, Remove background and video/audio need packs; the menu is rewritten when packs change.
    let packs = mory_sidecar::packs::Packs::new(crate::packs_dir());
    let upscale_ready = packs.is_installed(mory_sidecar::packs::REALESRGAN);
    let nobg_ready = crate::commands::remove_bg_ready();
    let ffmpeg_ready = packs.is_installed(mory_sidecar::packs::FFMPEG);
    // Every pair the converter's engines make with the packs at hand, grouped
    // like the converter lists them.
    let groups = mory_tools::converter::formats();
    let targets = |ext: &str| {
        mory_tools::converter::targets(ext)
            .iter()
            .filter(|t| t.packs.iter().all(|p| packs.is_installed(p)))
            .map(|t| {
                let group = groups.iter().find(|(f, _)| *f == t.format).map_or("other", |(_, g)| *g);
                mory_shell::ConvertTarget::new(t.format, group)
            })
            .collect()
    };
    // The release installer puts the menu's DLL next to the exe (D-055).
    let dll = exe.with_file_name(mory_shell::registry::HANDLER_DLL);
    let dll = dll.is_file().then(|| dll.to_string_lossy().into_owned());
    mory_shell::registry::register(
        &exe.to_string_lossy(),
        dll.as_deref(),
        &shell.tools,
        &|tool, ext| {
            mory_tools::opens(tool, ext)
                && match tool {
                    mory_core::ToolId::Upscale => upscale_ready,
                    mory_core::ToolId::RemoveBackground => nobg_ready,
                    mory_core::ToolId::PdfEditor => packs.is_installed(mory_sidecar::packs::MUPDF),
                    // Something this file converts into with the packs at hand.
                    mory_core::ToolId::Converter => mory_tools::converter::targets(ext)
                        .iter()
                        .any(|t| t.packs.iter().all(|p| packs.is_installed(p))),
                    // Video and audio go through the FFmpeg pack.
                    _ if mory_tools::needs_ffmpeg(ext) => ffmpeg_ready,
                    _ => true,
                }
        },
        &targets,
        texts,
    )
}
