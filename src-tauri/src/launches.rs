//! Launch requests from the command line, Explorer and second instances.
//!
//! Explorer's classic menu starts one `morytools.exe` per selected file; the
//! single-instance plugin forwards each to us. Requests are collected until
//! none has arrived for `QUIET`, merged by intent (same tool, action, mode)
//! and then handled as one batch: quick actions run headless with one
//! notification, everything else goes to the frontend. Requests that arrive
//! before the frontend listens are kept until it asks (`take_launches`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mory_core::LaunchRequest;
use tauri::{AppHandle, Emitter, Manager};

use crate::{events, quick, AppState};

const QUIET: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct Launches {
    pending: Mutex<Vec<LaunchRequest>>,
    last_arrival: Mutex<Option<Instant>>,
    flushing: AtomicBool,
    /// Frontend-bound batches waiting for it to mount, and whether it has.
    for_frontend: Mutex<(bool, Vec<LaunchRequest>)>,
}

impl Launches {
    /// Requests the frontend missed while loading; from now on it gets events.
    pub fn take_for_frontend(&self) -> Vec<LaunchRequest> {
        let mut guard = self.for_frontend.lock().unwrap_or_else(|e| e.into_inner());
        guard.0 = true;
        std::mem::take(&mut guard.1)
    }

    fn deliver(&self, app: &AppHandle, req: LaunchRequest) {
        let mut guard = self.for_frontend.lock().unwrap_or_else(|e| e.into_inner());
        if guard.0 {
            drop(guard);
            let _ = app.emit(events::LAUNCH_REQUEST, &req);
        } else {
            guard.1.push(req);
        }
    }

    /// True while a batch is being collected or processed.
    pub fn busy(&self) -> bool {
        self.flushing.load(Ordering::SeqCst)
    }
}

/// Merges requests with the same intent, keeping first-seen order.
fn merge(requests: Vec<LaunchRequest>) -> Vec<LaunchRequest> {
    let mut merged: Vec<LaunchRequest> = Vec::new();
    for req in requests {
        match merged.iter_mut().find(|m| m.same_intent(&req)) {
            Some(m) => {
                for file in req.files {
                    if !m.files.contains(&file) {
                        m.files.push(file);
                    }
                }
            }
            None => merged.push(req),
        }
    }
    merged
}

pub fn receive(app: &AppHandle, req: LaunchRequest) {
    if req.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    let launches = &state.launches;
    launches.pending.lock().unwrap_or_else(|e| e.into_inner()).push(req);
    *launches.last_arrival.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    if launches.flushing.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || flush(&app));
}

fn flush(app: &AppHandle) {
    let state = app.state::<AppState>();
    let launches = &state.launches;
    loop {
        // Wait for the burst of per-file processes to end.
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let last = *launches.last_arrival.lock().unwrap_or_else(|e| e.into_inner());
            if last.is_none_or(|t| t.elapsed() >= QUIET) {
                break;
            }
        }
        let batch = std::mem::take(&mut *launches.pending.lock().unwrap_or_else(|e| e.into_inner()));
        for req in merge(batch) {
            if req.quick {
                quick::run_batch(app, &req);
            } else {
                launches.deliver(app, req);
            }
        }
        // Requests that arrived while we worked get their own round; checked
        // under the lock so a concurrent `receive` cannot slip between.
        let pending = launches.pending.lock().unwrap_or_else(|e| e.into_inner());
        if pending.is_empty() {
            launches.flushing.store(false, Ordering::SeqCst);
            break;
        }
    }
    quick::exit_if_headless(app);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use mory_core::ToolId;

    use super::*;

    fn quick(file: &str) -> LaunchRequest {
        LaunchRequest {
            tool: Some(ToolId::Compress),
            quick: true,
            files: vec![PathBuf::from(file)],
            ..Default::default()
        }
    }

    #[test]
    fn merges_same_intent_and_drops_duplicates() {
        let open = LaunchRequest {
            tool: Some(ToolId::CropStretch),
            files: vec!["c.png".into()],
            ..Default::default()
        };
        let merged = merge(vec![quick("a.png"), open.clone(), quick("b.png"), quick("a.png")]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].files, vec![PathBuf::from("a.png"), PathBuf::from("b.png")]);
        assert_eq!(merged[1], open);
    }
}
