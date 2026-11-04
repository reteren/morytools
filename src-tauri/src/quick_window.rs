//! The small progress window of an Explorer quick action (2.3.4, the author:
//! a small rusty window with a slot where the saw rides and the percentage
//! fills). Settings → Explorer menu can turn it off
//! (`shell.quick_progress`); then the batch ends with a Windows notification
//! as before.
//!
//! One window per batch, label `quick-<n>`, loading `index.html#quick`
//! (`src/quick/QuickProgress.svelte`). The page polls `quick_snapshot` for
//! its label: no event can be missed while the page is still loading. The
//! batch's files may run side by side (lanes), so the bar is the mean of
//! every file's own progress.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use mory_core::CancelToken;
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

/// Window size in CSS pixels: a plate with the saw's slot.
const WIDTH: f64 = 400.0;
const HEIGHT: f64 = 148.0;
/// How long the finished state stays up before the window goes.
const LINGER: Duration = Duration::from_millis(2600);

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSnapshot {
    /// "Convert to JPG", "Upscale ×2"…
    pub title: String,
    pub total: usize,
    /// Files finished, whatever the outcome.
    pub done: usize,
    pub failed: usize,
    /// The whole batch, 0..1.
    pub fraction: f32,
    /// Name of the file most recently started.
    pub current: String,
    pub cancelling: bool,
    pub finished: bool,
    /// "3 files · −40%" when finished.
    pub summary: String,
}

pub struct QuickRun {
    label: String,
    snapshot: Mutex<QuickSnapshot>,
    fractions: Mutex<Vec<f32>>,
    started: AtomicUsize,
    pub cancel: CancelToken,
}

static RUNS: LazyLock<Mutex<HashMap<String, Arc<QuickRun>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT: AtomicUsize = AtomicUsize::new(1);

impl QuickRun {
    fn snapshot_mut(&self) -> std::sync::MutexGuard<'_, QuickSnapshot> {
        self.snapshot.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// File `i` started.
    pub fn start(&self, name: &str) {
        self.started.fetch_add(1, Ordering::SeqCst);
        self.snapshot_mut().current = name.to_string();
    }

    /// File `i` is `fraction` done.
    pub fn progress(&self, i: usize, fraction: f32) {
        let mean = {
            let mut f = self.fractions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = f.get_mut(i) {
                *slot = fraction.clamp(0.0, 1.0);
            }
            f.iter().sum::<f32>() / f.len().max(1) as f32
        };
        self.snapshot_mut().fraction = mean;
    }

    /// File `i` ended (`ok` false: failed or cancelled).
    pub fn end(&self, i: usize, ok: bool) {
        self.progress(i, 1.0);
        let mut s = self.snapshot_mut();
        s.done += 1;
        if !ok {
            s.failed += 1;
        }
    }

    pub fn request_cancel(&self) {
        self.cancel.cancel();
        self.snapshot_mut().cancelling = true;
    }

    /// Shows the outcome for a moment, then closes the window.
    pub fn finish(&self, app: &AppHandle, summary: String) {
        {
            let mut s = self.snapshot_mut();
            s.finished = true;
            s.fraction = 1.0;
            s.summary = summary;
        }
        std::thread::sleep(LINGER);
        if let Some(w) = app.get_webview_window(&self.label) {
            let _ = w.close();
        }
        RUNS.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.label);
    }
}

/// Opens the window for a batch of `total` files, bottom right above the
/// taskbar, without taking the focus from Explorer. `None` when switched
/// off in Settings or when the window cannot be made (the batch runs anyway).
pub fn open(app: &AppHandle, title: &str, total: usize) -> Option<Arc<QuickRun>> {
    let state = app.state::<crate::AppState>();
    if !state.settings().shell.quick_progress {
        return None;
    }
    let label = format!("quick-{}", NEXT.fetch_add(1, Ordering::SeqCst));
    let run = Arc::new(QuickRun {
        label: label.clone(),
        snapshot: Mutex::new(QuickSnapshot { title: title.to_string(), total, ..Default::default() }),
        fractions: Mutex::new(vec![0.0; total]),
        started: AtomicUsize::new(0),
        cancel: CancelToken::new(),
    });
    RUNS.lock().unwrap_or_else(|e| e.into_inner()).insert(label.clone(), run.clone());

    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html#quick".into()))
        .title(format!("morytools · {title}"))
        .inner_size(WIDTH, HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false);
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let x = (area.position.x as f64 + area.size.width as f64) / scale - WIDTH - 16.0;
        let y = (area.position.y as f64 + area.size.height as f64) / scale - HEIGHT - 16.0;
        builder = builder.position(x, y);
    }
    match builder.build() {
        Ok(_) => Some(run),
        Err(e) => {
            tracing::warn!("quick progress window: {e}");
            RUNS.lock().unwrap_or_else(|e| e.into_inner()).remove(&label);
            None
        }
    }
}

fn run_of(label: &str) -> Option<Arc<QuickRun>> {
    RUNS.lock().unwrap_or_else(|e| e.into_inner()).get(label).cloned()
}

/// The page's view of its batch.
#[tauri::command]
pub fn quick_snapshot(window: tauri::WebviewWindow) -> Option<QuickSnapshot> {
    run_of(window.label()).map(|r| r.snapshot_mut().clone())
}

/// The window's Cancel: files running stop, the rest are skipped.
#[tauri::command]
pub fn quick_cancel(window: tauri::WebviewWindow) {
    if let Some(run) = run_of(window.label()) {
        run.request_cancel();
    }
}
