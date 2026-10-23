//! The Tauri shell around `mory-tools`. Nothing here processes pixels: this
//! crate wires windows, commands, launch arguments, the staging folder and
//! the Explorer menu (docs/ARCHITECTURE.md).

mod clipboard;
mod commands;
mod logging;
mod shell;
mod staging;
mod state;
mod system_language;

use std::path::PathBuf;

use mory_core::settings;
use mory_core::{LaunchRequest, ShellCommand, ToolStatus};
use tauri::{Emitter, Manager, RunEvent};

pub use state::AppState;

/// Event names. Mirrored in `src/lib/ipc.ts`.
pub mod events {
    /// `{ jobId, fraction }` while a tool runs.
    pub const JOB_PROGRESS: &str = "job://progress";
    /// A `LaunchRequest` from a second launch (Explorer menu, Open with, ...).
    pub const LAUNCH_REQUEST: &str = "launch://request";
}

/// `%APPDATA%\morytools`: settings, logs.
pub fn config_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("morytools")
}

/// `%LOCALAPPDATA%\morytools\packs`: FFmpeg, models, ... (machine-local, big).
pub fn packs_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("morytools")
        .join("packs")
}

pub fn run() {
    let log_guard = logging::init(&config_dir().join("logs"));
    logging::install_panic_hook();
    tracing::info!("morytools starting");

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
    let state = AppState::new(settings, settings_path).expect("cannot create the staging folder");

    let app = tauri::Builder::default()
        // Must be the first plugin: a second `morytools.exe` (Explorer starts
        // one per selected file) hands its argv to us and exits.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let req = LaunchRequest::parse(argv.into_iter().skip(1));
            if !req.is_empty() {
                let _ = app.emit(events::LAUNCH_REQUEST, &req);
            }
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .setup(move |app| {
            clipboard::cleanup_old_files();
            if !request.is_empty() {
                app.state::<AppState>().set_initial_launch(request.clone());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_tools,
            commands::get_settings,
            commands::get_system_languages,
            commands::set_settings,
            commands::default_output_folder,
            commands::take_initial_launch,
            commands::probe_files,
            commands::cancel_job,
            commands::resize_image,
            commands::crop_stretch,
            commands::probe_animation,
            commands::trim_transparent_bounds,
            commands::save_result,
            commands::save_result_to,
            commands::copy_image_to_clipboard,
            commands::paste_from_clipboard,
            commands::begin_drag,
        ])
        .build(tauri::generate_context!())
        .expect("error while building morytools");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            handle.state::<AppState>().staging.cleanup();
        }
    });
}

fn handle_shell_command(cmd: ShellCommand) -> i32 {
    let result = match cmd {
        ShellCommand::Register => {
            let s = settings::load(&config_dir().join("settings.json"));
            let ready: Vec<_> = mory_tools::registry()
                .into_iter()
                .filter(|t| t.status != ToolStatus::Planned)
                .map(|t| t.id)
                .collect();
            std::env::current_exe().and_then(|exe| {
                if s.shell.context_menu {
                    mory_shell::registry::register(&exe.to_string_lossy(), &s.shell.tools, &ready)
                } else {
                    mory_shell::registry::unregister()
                }
            })
        }
        ShellCommand::Unregister => mory_shell::registry::unregister(),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("shell command {cmd:?} failed: {e}");
            1
        }
    }
}
