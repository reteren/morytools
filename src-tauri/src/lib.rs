//! The Tauri shell around `mory-tools`. Nothing here processes pixels: this
//! crate wires windows, commands, launch arguments, the staging folder and
//! the Explorer menu (docs/ARCHITECTURE.md).

#[cfg(windows)]
mod clipboard;
mod clipboard_files;
#[cfg(not(windows))]
mod clipboard_mac;
mod commands;
mod downloader;
mod editor;
#[cfg(windows)]
mod explorer;
mod font_maker;
mod launches;
mod logging;
#[cfg(target_os = "macos")]
mod mac_menu;
mod quick;
mod quick_window;
#[cfg(windows)]
mod screen;
mod selftest;
#[cfg_attr(not(windows), path = "shell_unsupported.rs")]
mod shell;
mod staging;
mod state;
mod system_language;
mod ui_scale;
#[cfg_attr(not(any(windows, target_os = "macos")), path = "updates_unsupported.rs")]
mod updates;
mod win11_menu;

use std::path::PathBuf;

use mory_core::settings;
use mory_core::{LaunchRequest, ShellCommand};
use tauri::{Manager, RunEvent};

pub use state::AppState;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    /// The release notes, plain text.
    pub notes: Option<String>,
    /// Bytes to download, when the manifest says so.
    pub size: Option<u64>,
    /// This copy was put here by the installer, so it can be updated in place.
    pub installed: bool,
}

/// Event names. Mirrored in `src/lib/ipc.ts`.
pub mod events {
    /// `{ jobId, fraction }` while a tool runs.
    pub const JOB_PROGRESS: &str = "job://progress";
    /// A `LaunchRequest` from a second launch (Explorer menu, Open with, ...).
    pub const LAUNCH_REQUEST: &str = "launch://request";
    /// `{ jobId, stage, fraction, speed, eta }` while Downloader fetches.
    pub const DOWNLOAD_PROGRESS: &str = "download://progress";
    /// An app action picked in the macOS menu bar, such as `"settings"`.
    pub const MENU_ACTION: &str = "menu://action";
}

/// Settings and other small files (`mory_core::paths`).
pub fn config_dir() -> PathBuf {
    mory_core::paths::config_dir()
}

/// FFmpeg, models, ... (machine-local, big).
pub fn packs_dir() -> PathBuf {
    mory_core::paths::packs_dir()
}

/// The first argument that runs the self-test instead of the app.
pub const SELF_TEST_ARG: &str = "--self-test";

/// The first argument that opens the window, runs the self-test with the
/// WebView's answers and quits: what CI uses to ask a real WKWebView.
pub const SELF_TEST_WINDOW_ARG: &str = "--self-test-window";

pub fn run() {
    let log_guard = logging::init(&mory_core::paths::logs_dir());
    logging::install_panic_hook();
    tracing::info!("morytools starting");

    // `morytools --self-test`: the checks and the zip, no window (docs/MACOS.md, stage 2).
    if std::env::args().nth(1).as_deref() == Some(SELF_TEST_ARG) {
        let code = match selftest::build(None, &mory_core::JobContext::detached()) {
            Ok((path, passed)) => {
                println!("{} {}", if passed { "passed" } else { "FAILED" }, path.display());
                i32::from(!passed)
            }
            Err(e) => {
                eprintln!("self-test: {e}");
                2
            }
        };
        drop(log_guard);
        std::process::exit(code);
    }

    let request = LaunchRequest::parse(std::env::args().skip(1));

    // The installer runs `morytools.exe --register-shell`, the uninstaller
    // `--unregister-shell`: registry work only, no window.
    if let Some(cmd) = request.shell {
        let code = handle_shell_command(cmd);
        drop(log_guard);
        std::process::exit(code);
    }

    let settings_path = config_dir().join("settings.json");
    let settings = settings::load(&settings_path);
    #[cfg(windows)]
    {
        let shell = settings.shell.clone();
        // Off the start path: a registry read, and a write only after a Photoshop update.
        std::thread::spawn(move || explorer::reclaim_file_types(&shell));
    }
    let state = AppState::new(settings, settings_path).expect("cannot create the staging folder");

    let app = tauri::Builder::default()
        // Must be the first plugin: a second `morytools.exe` (Explorer starts
        // one per selected file) hands its argv to us and exits.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let req = LaunchRequest::parse(argv.into_iter().skip(1));
            // Quick actions stay headless; anything else brings the window up.
            if !req.quick {
                show_main(app);
            }
            launches::receive(app, req);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init());
    #[cfg(any(windows, target_os = "macos"))]
    let app = app.plugin(tauri_plugin_updater::Builder::new().build());
    #[cfg(target_os = "macos")]
    let app = app
        .menu(mac_menu::build)
        .on_menu_event(|handle, event| mac_menu::on_event(handle, event.id().as_ref()));

    let app = app
        .manage(state)
        .setup(move |app| {
            #[cfg(not(windows))]
            clipboard_mac::cleanup_old_files();
            #[cfg(target_os = "macos")]
            updates::remove_leftovers();
            #[cfg(windows)]
            {
                clipboard::cleanup_old_files();
                updates::remove_leftovers();
                set_taskbar_icon(app.handle());
            }
            // Before the first show: a small screen gets the page zoomed out
            // and the window sized to it (D-098).
            if let Some(w) = app.get_webview_window("main") {
                ui_scale::install(&w);
            }
            // The window starts hidden (tauri.conf.json) so a quick action
            // from Explorer never flashes it.
            if !request.quick {
                show_main(app.handle());
                // A laptop screen opens the window maximized (D-125).
                if let Some(w) = app.get_webview_window("main") {
                    ui_scale::maximize_if_small(&w);
                }
            }
            launches::receive(app.handle(), request.clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::run_self_test,
            commands::self_test_window,
            editor::editor_fonts,
            editor::editor_font_file,
            downloader::downloader_status,
            downloader::downloader_update,
            downloader::downloader_probe,
            downloader::downloader_fetch,
            font_maker::font_build,
            font_maker::font_install,
            font_maker::font_project_save,
            font_maker::font_project_load,
            font_maker::font_import,
            font_maker::font_render_png,
            editor::editor_put_png,
            editor::editor_filter,
            editor::editor_filter_raw,
            editor::editor_style_raw,
            editor::editor_style_forget,
            editor::editor_patterns,
            editor::editor_pattern_raw,
            editor::editor_gradient_presets,
            editor::editor_save_gradient,
            editor::editor_import_gradients,
            editor::editor_delete_gradient,
            editor::editor_save_project,
            editor::editor_open_project,
            editor::editor_export,
            editor::editor_decode,
            editor::editor_open_psd,
            editor::editor_save_psd,
            commands::list_tools,
            commands::get_settings,
            commands::get_system_languages,
            commands::set_settings,
            commands::default_output_folder,
            commands::take_initial_launch,
            commands::probe_files,
            commands::cancel_job,
            commands::batch_plan,
            quick_window::quick_snapshot,
            quick_window::quick_cancel,
            commands::win11_menu_status,
            commands::set_win11_menu,
            commands::mcp_command,
            commands::mcp_clients,
            commands::mcp_configure,
            commands::crop_stretch,
            commands::find_video_loops,
            commands::compress_image,
            commands::compress_defaults,
            commands::texture_rip,
            commands::ico_generate,
            commands::save_ico_bundle,
            commands::ico_entries,
            commands::metadata_read,
            commands::color_palette,
            commands::color_similar,
            commands::text_styles,
            commands::style_text,
            commands::style_mix,
            commands::text_render,
            commands::ascii_fonts,
            commands::ascii_make,
            commands::copy_text_to_clipboard,
            commands::convert_formats,
            commands::convert_targets,
            commands::convert_file,
            commands::pdf_info,
            commands::pdf_render,
            commands::pdf_edit,
            commands::pdf_compare,
            commands::pdf_languages,
            commands::sprite_slice_rects,
            commands::sprite_slice,
            commands::sprite_pack,
            commands::sprite_write_json,
            commands::palette_export,
            commands::capture_screen,
            commands::metadata_strip,
            commands::metadata_export,
            commands::list_packs,
            commands::install_pack,
            commands::install_pack_file,
            commands::remove_pack,
            commands::upscale_models,
            commands::upscale_image,
            commands::remove_bg_mask,
            commands::remove_bg_render,
            commands::remove_bg_preview,
            commands::remove_bg_zone,
            commands::remove_bg_prepare,
            commands::repix_render,
            commands::repix_edit,
            commands::probe_animation,
            commands::probe_media,
            commands::video_frame,
            commands::video_strip,
            commands::save_result,
            commands::save_result_to,
            commands::copy_image_to_clipboard,
            commands::paste_from_clipboard,
            commands::begin_drag,
            updates::update_check,
            updates::update_download,
            updates::update_apply,
        ])
        .build(tauri::generate_context!())
        .expect("error while building morytools");

    app.run(|handle, event| {
        // Finder's Open With and files dropped on the Dock icon (Info.plist
        // lists the kinds); the same intake as a second launch on Windows.
        #[cfg(target_os = "macos")]
        if let RunEvent::Opened { urls } = &event {
            let files: Vec<PathBuf> = urls.iter().filter_map(|u| u.to_file_path().ok()).collect();
            if !files.is_empty() {
                show_main(handle);
                launches::receive(handle, LaunchRequest { files, ..Default::default() });
            }
        }
        if let RunEvent::Exit = event {
            let state = handle.state::<AppState>();
            // External programs must not outlive the window (a download of
            // gigabytes, say); they also hold files of the staging folder.
            state.stop_jobs(std::time::Duration::from_secs(2));
            state.staging.cleanup();
        }
    });
}

/// Tauri sets only the window's small icon (title bar). Without a big one the
/// taskbar and Alt+Tab take the icon Explorer cached for this exe path, which
/// stays the old picture after an update. The big icon comes from the exe's
/// own icon resource, the one tauri-build embeds from `icons/icon.ico`.
#[cfg(windows)]
fn set_taskbar_icon(app: &tauri::AppHandle) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, SendMessageW, ICON_BIG, IMAGE_ICON, LR_DEFAULTCOLOR, SM_CXICON,
        SM_CYICON, WM_SETICON,
    };
    /// `tauri_utils::platform::WINDOWS_APP_ICON_RESOURCE_ID`.
    const APP_ICON: usize = 32512;
    let Some(w) = app.get_webview_window("main") else { return };
    let Ok(hwnd) = w.hwnd() else { return };
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let size = (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON));
        let Ok(icon) = LoadImageW(
            Some(module.into()),
            PCWSTR(APP_ICON as *const u16),
            IMAGE_ICON,
            size.0,
            size.1,
            LR_DEFAULTCOLOR,
        ) else {
            return;
        };
        SendMessageW(
            HWND(hwnd.0),
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(icon.0 as isize)),
        );
    }
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

#[cfg(windows)]
fn handle_shell_command(cmd: ShellCommand) -> i32 {
    let result = match cmd {
        ShellCommand::Register => {
            let s = settings::load(&config_dir().join("settings.json"));
            explorer::apply_explorer_menu(&s.shell, &s.general.language)
        }
        ShellCommand::Unregister => mory_shell::registry::unregister(),
        // The Windows 11 menu package: exit codes of its own (1223 = the
        // administrator prompt was refused).
        ShellCommand::RegisterWin11 => return win11_menu::run(true),
        ShellCommand::UnregisterWin11 => return win11_menu::run(false),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("shell command {cmd:?} failed: {e}");
            1
        }
    }
}

#[cfg(not(windows))]
fn handle_shell_command(cmd: ShellCommand) -> i32 {
    tracing::error!("shell command {cmd:?} is available on Windows only");
    1
}
