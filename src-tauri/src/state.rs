use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use mory_core::settings::Settings;
use mory_core::{CancelToken, MoryResult};

use crate::launches::Launches;
use crate::staging::Staging;
#[cfg(any(windows, target_os = "macos"))]
use crate::updates::Updates;

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub staging: Staging,
    /// Running jobs by the id the frontend gave them, for `cancel_job`.
    pub jobs: Mutex<HashMap<String, CancelToken>>,
    /// Launch requests: batching, quick actions, delivery to the frontend.
    pub launches: Launches,
    /// A newer version: found, downloaded (D-100).
    #[cfg(any(windows, target_os = "macos"))]
    pub updates: Updates,
}

impl AppState {
    pub fn new(settings: Settings, settings_path: PathBuf) -> MoryResult<AppState> {
        Ok(AppState {
            settings: Mutex::new(settings),
            settings_path,
            staging: Staging::create()?,
            jobs: Mutex::new(HashMap::new()),
            launches: Launches::default(),
            #[cfg(any(windows, target_os = "macos"))]
            updates: Updates::default(),
        })
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn start_job(&self, id: &str) -> CancelToken {
        let token = CancelToken::new();
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), token.clone());
        token
    }

    pub fn finish_job(&self, id: &str) {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    /// Cancels everything that runs and waits for it, at most `limit`.
    pub fn stop_jobs(&self, limit: std::time::Duration) {
        let running = || self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        running().values().for_each(CancelToken::cancel);
        let start = std::time::Instant::now();
        while !running().is_empty() && start.elapsed() < limit {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }

    pub fn cancel_job(&self, id: &str) {
        if let Some(t) = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).get(id) {
            t.cancel();
        }
    }
}
