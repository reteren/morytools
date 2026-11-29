//! The installer window (D-091): a borderless window with one webview that
//! shows the setup page in the app's own Foundry style (`setup/`, built by
//! `vite.setup.config.ts`). The page asks for what it needs over IPC; Install
//! runs the NSIS setup it carries, silently (`/S`), and the window shows its
//! progress by the bytes written into the chosen folder.
//!
//! Started by the app to update itself (D-100, `args.rs`), it asks nothing:
//! it waits for the app to close, installs into its folder and opens it again.
//!
//! The NSIS installer still does all the real work (files, uninstaller,
//! shortcuts, the Explorer menu hooks, WebView2): this window only replaces
//! its grey wizard. Without WebView2 the window cannot draw, so the carried
//! installer opens as it always did.

use std::borrow::Cow;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};
use std::{fs, thread};

use serde::Deserialize;
use serde_json::{json, Value};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
use tao::window::{Icon, Window, WindowBuilder};
use wry::http::header::CONTENT_TYPE;
use wry::http::{Request, Response, StatusCode};
use wry::{WebContext, WebViewBuilder, WebViewBuilderExtWindows};

use crate::args::Args;
use crate::system;

mod bundle {
    include!(concat!(env!("OUT_DIR"), "/bundle.rs"));
}

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The window, in logical pixels (the page is laid out for it).
const WIDTH: f64 = 640.0;
const HEIGHT: f64 = 420.0;
/// The exe's icon as tauri-winres stores it (IDI_APPLICATION's number).
const ICON_ID: u16 = 32512;
/// The page paints in well under this; past it the window shows anyway.
const SHOW_BY: Duration = Duration::from_secs(4);
/// How long an update waits for the app that started it to close. Past it the
/// NSIS installer closes whatever still runs from the folder.
const WAIT_FOR_APP: Duration = Duration::from_secs(20);
/// Progress never claims the end before the installer has exited.
const PROGRESS_CAP: f64 = 0.97;

/// A message from the page: `{ "cmd": "…", "id": 1, … }`.
#[derive(Deserialize)]
struct Ask {
    cmd: String,
    #[serde(default)]
    id: u32,
    #[serde(default)]
    dir: String,
    #[serde(default)]
    desktop: bool,
}

/// What wakes the event loop.
enum Wake {
    Ask(Ask),
    /// Script for the page: a reply or a progress tick.
    Eval(String),
    /// The install ended.
    Done(Result<(), String>),
}

pub fn run() {
    let args = Args::parse(std::env::args_os().skip(1));
    let event_loop = EventLoopBuilder::<Wake>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let Ok(window) = WindowBuilder::new()
        .with_title("morytools setup")
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_resizable(false)
        .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
        .with_visible(false)
        .with_window_icon(Icon::from_resource(ICON_ID, None).ok())
        .build(&event_loop)
    else {
        return fallback();
    };
    center(&window);

    // WebView2 keeps its profile beside the exe unless told otherwise: that
    // would leave a folder next to the installer in Downloads.
    let mut context = WebContext::new(Some(std::env::temp_dir().join("morytools-setup-webview")));
    let ipc = proxy.clone();
    let Ok(webview) = WebViewBuilder::new_with_web_context(&mut context)
        .with_custom_protocol("setup".into(), |_, request| serve(&request))
        .with_url("http://setup.localhost/index.html")
        .with_ipc_handler(move |request: Request<String>| {
            if let Ok(ask) = serde_json::from_str::<Ask>(request.body()) {
                let _ = ipc.send_event(Wake::Ask(ask));
            }
        })
        .with_background_color((43, 41, 38, 255))
        .with_devtools(cfg!(debug_assertions))
        .with_browser_accelerator_keys(false)
        .with_default_context_menus(false)
        .build(&window)
    else {
        return fallback();
    };

    let started = Instant::now();
    let mut shown = false;
    let mut installing = false;
    event_loop.run(move |event, _, flow| {
        // The profile must outlive the webview.
        let _ = &context;
        *flow = if shown { ControlFlow::Wait } else { ControlFlow::WaitUntil(started + SHOW_BY) };
        if !shown && started.elapsed() >= SHOW_BY {
            show(&window, &mut shown);
        }
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } if !installing => {
                *flow = ControlFlow::Exit
            }
            Event::UserEvent(Wake::Eval(js)) => {
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(Wake::Done(result)) => {
                installing = false;
                let outcome = match result {
                    Ok(()) => json!({ "done": true }),
                    Err(e) => json!({ "error": e }),
                };
                let _ = webview.evaluate_script(&event_js(&outcome));
            }
            Event::UserEvent(Wake::Ask(ask)) => {
                let reply = |value: Value| {
                    let _ = webview.evaluate_script(&format!("window.__setupReply({}, {})", ask.id, value));
                };
                match ask.cmd.as_str() {
                    "ready" => show(&window, &mut shown),
                    "info" => reply(info(&args, non_empty(&ask.dir))),
                    "browse" => reply(browse(&args, &window, &ask.dir)),
                    "install" if !installing => {
                        installing = true;
                        let proxy = proxy.clone();
                        let dir = PathBuf::from(&ask.dir);
                        let shortcuts = match (args.update, ask.desktop) {
                            (true, _) => Shortcuts::AsTheyAre,
                            (false, true) => Shortcuts::Make,
                            (false, false) => Shortcuts::None,
                        };
                        let wait = args.wait.filter(|_| args.update);
                        thread::spawn(move || {
                            if let Some(pid) = wait {
                                system::wait_for_exit(pid, WAIT_FOR_APP);
                            }
                            let result = install(&dir, shortcuts, &proxy);
                            let _ = proxy.send_event(Wake::Done(result));
                        });
                    }
                    "launch" => {
                        let dir = PathBuf::from(&ask.dir);
                        let _ = Command::new(dir.join(system::MAIN_EXE)).current_dir(&dir).spawn();
                        *flow = ControlFlow::Exit;
                    }
                    "drag" => {
                        let _ = window.drag_window();
                    }
                    "minimize" => window.set_minimized(true),
                    "close" if !installing => *flow = ControlFlow::Exit,
                    _ => {}
                }
            }
            _ => {}
        }
    });
}

fn show(window: &Window, shown: &mut bool) {
    if !*shown {
        *shown = true;
        window.set_visible(true);
        window.set_focus();
    }
}

fn center(window: &Window) {
    if let Some(monitor) = window.current_monitor().or_else(|| window.primary_monitor()) {
        let (screen, at, size) = (monitor.size(), monitor.position(), window.outer_size());
        let x = at.x + (screen.width as i32 - size.width as i32) / 2;
        let y = at.y + (screen.height as i32 - size.height as i32) / 2;
        window.set_outer_position(PhysicalPosition::new(x, y));
    }
}

fn event_js(value: &Value) -> String {
    format!("window.__setupEvent({value})")
}

fn non_empty(dir: &str) -> Option<PathBuf> {
    let dir = dir.trim();
    (!dir.is_empty()).then(|| PathBuf::from(dir))
}

/// The page from inside the exe.
fn serve(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = request.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    match bundle::UI.iter().find(|(name, _)| *name == path) {
        Some((name, bytes)) => Response::builder()
            .header(CONTENT_TYPE, mime(name))
            .body(Cow::Borrowed(*bytes))
            .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..]))),
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Cow::Borrowed(&[][..]))
            .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..]))),
    }
}

fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        "woff2" => "font/woff2",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

/// Everything the page shows before Install: the folder, what is there now,
/// whether morytools is open in it.
fn info(args: &Args, dir: Option<PathBuf>) -> Value {
    let installed = system::installed();
    let dir = dir
        .or_else(|| args.dir.clone())
        .or_else(|| installed.as_ref().map(|(d, _)| d.clone()).filter(|d| d.join(system::MAIN_EXE).exists()))
        .unwrap_or_else(system::default_dir);
    let here = installed
        .filter(|(d, _)| same_dir(d, &dir) && d.join(system::MAIN_EXE).exists())
        .map(|(_, version)| version);
    let desktop_link = system::desktop().is_some_and(|d| d.join("morytools.lnk").exists());
    json!({
        "version": VERSION,
        "dir": dir,
        "installed": here,
        "newer": here.as_deref().is_some_and(|v| system::compare_versions(v, VERSION) > 0),
        "running": system::running_in(&dir),
        // A fresh install puts the shortcut there; a reinstall keeps what the user had.
        "desktop": here.is_none() || desktop_link,
        "packaged": !bundle::PAYLOAD.is_empty(),
        "update": args.update,
        "lang": args.lang,
    })
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    norm(a) == norm(b)
}

/// A folder picked in the system dialog. Files never go loose into a folder
/// the user named: a pick other than a `morytools` folder gets one inside.
fn browse(args: &Args, window: &Window, current: &str) -> Value {
    let start = Path::new(current);
    let start = if start.exists() { start } else { start.parent().unwrap_or(start) };
    let picked = rfd::FileDialog::new()
        .set_title("Folder for morytools")
        .set_directory(start)
        .set_parent(window)
        .pick_folder();
    match picked {
        Some(dir) => {
            let named =
                dir.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("morytools"));
            let dir = if named { dir } else { dir.join("morytools") };
            info(args, Some(dir))
        }
        None => Value::Null,
    }
}

/// What the NSIS setup does about the Start menu and desktop shortcuts.
enum Shortcuts {
    Make,
    None,
    /// An update: whatever the user kept of them stays.
    AsTheyAre,
}

/// Runs the carried NSIS setup silently into `dir`, sending progress ticks.
fn install(dir: &Path, shortcuts: Shortcuts, proxy: &EventLoopProxy<Wake>) -> Result<(), String> {
    if bundle::PAYLOAD.is_empty() {
        return Err("noPayload".into());
    }
    let exe = std::env::temp_dir().join(format!("morytools_{VERSION}_nsis.exe"));
    fs::write(&exe, bundle::PAYLOAD).map_err(|e| format!("write: {e}"))?;
    // A little before now: file times are coarse, and a file the installer
    // opens at once must count.
    let since = SystemTime::now() - Duration::from_secs(1);
    let mut cmd = Command::new(&exe);
    cmd.arg("/S");
    match shortcuts {
        Shortcuts::Make => {}
        Shortcuts::None => drop(cmd.arg("/NS")),
        Shortcuts::AsTheyAre => drop(cmd.arg("/UPDATE")),
    }
    // NSIS takes the rest of the line after /D= as the folder, unquoted.
    cmd.raw_arg(format!("/D={}", dir.display()));
    let result = match cmd.spawn() {
        Err(e) => Err(format!("start: {e}")),
        Ok(mut child) => loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break Ok(()),
                Ok(Some(status)) => break Err(format!("code {}", status.code().unwrap_or(-1))),
                Err(e) => break Err(format!("wait: {e}")),
                Ok(None) => {
                    // Unknown size (a build without it): no fraction, the stripes just travel.
                    let fraction = written_since(dir, since) as f64 / bundle::EXPECTED_SIZE as f64;
                    let fraction = fraction.is_finite().then(|| fraction.min(PROGRESS_CAP));
                    let _ = proxy.send_event(Wake::Eval(event_js(&json!({ "progress": fraction }))));
                    thread::sleep(Duration::from_millis(100));
                }
            }
        },
    };
    let _ = fs::remove_file(&exe);
    result
}

/// Bytes of the files under `dir` written since `since` (the installer
/// rewrites every file it owns, so an update counts from zero too).
fn written_since(dir: &Path, since: SystemTime) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(m) if m.is_dir() => written_since(&entry.path(), since),
            Ok(m) if m.modified().is_ok_and(|t| t >= since) => m.len(),
            _ => 0,
        })
        .sum()
}

/// No window or no WebView2: the carried installer opens as it always did.
fn fallback() {
    if bundle::PAYLOAD.is_empty() {
        return;
    }
    let exe = std::env::temp_dir().join(format!("morytools_{VERSION}_nsis.exe"));
    if fs::write(&exe, bundle::PAYLOAD).is_ok() {
        let _ = Command::new(&exe).spawn();
    }
}
