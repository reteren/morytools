use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use mory_core::settings::Settings;
use mory_core::{CancelToken, LaunchRequest, MoryResult};

use crate::staging::Staging;

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub staging: Staging,
    /// Running jobs by the id the frontend gave them, for `cancel_job`.
    pub jobs: Mutex<HashMap<String, CancelToken>>,
    /// What the first launch asked for. The frontend takes it once on mount;
    /// later launches arrive as events instead.
    initial_launch: Mutex<Option<LaunchRequest>>,
}

impl AppState {
    pub fn new(settings: Settings, settings_path: PathBuf) -> MoryResult<AppState> {
        Ok(AppState {
            settings: Mutex::new(settings),
            settings_path,
            staging: Staging::create()?,
            jobs: Mutex::new(HashMap::new()),
            initial_launch: Mutex::new(None),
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

    pub fn cancel_job(&self, id: &str) {
        if let Some(t) = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).get(id) {
            t.cancel();
        }
    }

    pub fn set_initial_launch(&self, req: LaunchRequest) {
        *self.initial_launch.lock().unwrap_or_else(|e| e.into_inner()) = Some(req);
    }

    pub fn take_initial_launch(&self) -> Option<LaunchRequest> {
        self.initial_launch.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}
