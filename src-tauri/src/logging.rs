//! Daily logs under `%APPDATA%\morytools\logs`.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

const LOG_PREFIX: &str = "morytools.log.";
const KEEP_DAYS: usize = 7;

/// The guard must live until the app exits so queued log lines are flushed.
pub fn init(log_dir: &Path) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    if let Err(error) = fs::create_dir_all(log_dir) {
        eprintln!("morytools: cannot create log dir {log_dir:?}: {error}");
        return None;
    }

    prune_old_logs(log_dir);
    let appender = match tracing_appender::rolling::RollingFileAppender::builder()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("morytools.log")
        .build(log_dir)
    {
        Ok(appender) => appender,
        Err(error) => {
            eprintln!("morytools: cannot open log file in {log_dir:?}: {error}");
            return None;
        }
    };
    let (writer, guard) = tracing_appender::non_blocking(appender);
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::Layer;
    // oxipng logs a line per image at INFO; a 30-file Explorer batch would
    // bury everything else.
    let filter = tracing_subscriber::filter::Targets::new()
        .with_default(tracing::Level::INFO)
        .with_target("oxipng", tracing::Level::WARN);
    let layer = tracing_subscriber::fmt::layer().with_writer(writer).with_ansi(false).with_filter(filter);
    if let Err(error) = tracing_subscriber::registry().with(layer).try_init() {
        eprintln!("morytools: cannot install log subscriber: {error}");
        return None;
    }

    let prune_dir = log_dir.to_path_buf();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(3600));
        prune_old_logs(&prune_dir);
    });

    Some(guard)
}

/// Log panics while preserving Rust's usual stderr output.
pub fn install_panic_hook() {
    let log_dir = crate::config_dir().join("logs");
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "non-string panic payload".to_owned());
        let location = info.location().map_or_else(|| "unknown location".to_owned(), ToString::to_string);
        // Release uses panic=abort, so the non-blocking tracing queue may never
        // flush. Write this line synchronously before the process can abort.
        if let Ok(mut writer) = tracing_appender::rolling::RollingFileAppender::builder()
            .rotation(tracing_appender::rolling::Rotation::DAILY)
            .filename_prefix("morytools.log")
            .build(&log_dir)
        {
            let _ = writeln!(writer, "panic at {location}: {message}");
            let _ = writer.flush();
        }
        previous(info);
    }));
}

/// Keep seven most recent dated logs; leave unrelated files untouched.
fn prune_old_logs(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut dates = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(stem) = name.strip_prefix(LOG_PREFIX) else {
            continue;
        };
        if let Some(date) = stem.strip_suffix(".tmp") {
            if is_date(date) {
                let _ = fs::remove_file(dir.join(name));
            }
        } else if is_date(stem) {
            dates.push(name);
        }
    }
    dates.sort();
    for name in dates.into_iter().rev().skip(KEEP_DAYS) {
        let _ = fs::remove_file(dir.join(name));
    }
}

fn is_date(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_keeps_seven_newest_logs_and_other_files() {
        let dir = tempfile::tempdir().unwrap();
        for day in 1..=12 {
            fs::write(dir.path().join(format!("morytools.log.2026-08-{day:02}")), "log").unwrap();
        }
        fs::write(dir.path().join("morytools.log.2026-08-06.tmp"), "old").unwrap();
        fs::write(dir.path().join("notes.txt"), "keep").unwrap();

        prune_old_logs(dir.path());

        for day in 1..=12 {
            assert_eq!(dir.path().join(format!("morytools.log.2026-08-{day:02}")).exists(), day >= 6);
        }
        assert!(!dir.path().join("morytools.log.2026-08-06.tmp").exists());
        assert!(dir.path().join("notes.txt").exists());
    }
}
