//! Cancellation and progress, shared by every tool.
//!
//! A tool never talks to the UI. It receives a `JobContext`, calls
//! `ctx.progress(f)` now and then and `ctx.check()?` inside loops. The app
//! turns progress into events; the CLI prints it; a quick action ignores it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::error::{MoryError, MoryResult};

#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

type ProgressFn = dyn Fn(f32) + Send + Sync;

pub struct JobContext {
    cancel: CancelToken,
    on_progress: Box<ProgressFn>,
}

impl JobContext {
    pub fn new(cancel: CancelToken, on_progress: impl Fn(f32) + Send + Sync + 'static) -> Self {
        Self { cancel, on_progress: Box::new(on_progress) }
    }

    /// A context that is never cancelled and reports nowhere — for tests and
    /// one-shot CLI calls.
    pub fn detached() -> Self {
        Self::new(CancelToken::new(), |_| {})
    }

    /// Reports progress in `0.0..=1.0`. Values outside are clamped.
    pub fn progress(&self, fraction: f32) {
        (self.on_progress)(fraction.clamp(0.0, 1.0));
    }

    /// `Err(Cancelled)` once the user pressed cancel. Call it between units of
    /// work (frames, tiles, files) — never hold a lock across it.
    pub fn check(&self) -> MoryResult<()> {
        if self.cancel.is_cancelled() {
            Err(MoryError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn cancel_is_seen_by_clones() {
        let token = CancelToken::new();
        let ctx = JobContext::new(token.clone(), |_| {});
        assert!(ctx.check().is_ok());
        token.cancel();
        assert!(matches!(ctx.check(), Err(MoryError::Cancelled)));
    }

    #[test]
    fn progress_is_clamped() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let ctx = JobContext::new(CancelToken::new(), move |f| sink.lock().unwrap().push(f));
        ctx.progress(-1.0);
        ctx.progress(0.5);
        ctx.progress(7.0);
        assert_eq!(*seen.lock().unwrap(), vec![0.0, 0.5, 1.0]);
    }
}
