use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const HEARTBEAT: Duration = Duration::from_secs(60);

/// Keep alive for the life of the app; dropping it stops the heartbeat.
pub struct Guard {
    _stop_heartbeat: Sender<()>,
}

/// Epoch-ms suffix of `padvibe_<n>.log`, or None for any other file name.
fn log_stamp(name: &str) -> Option<u128> {
    name.strip_prefix("padvibe_")?.strip_suffix(".log")?.parse().ok()
}

/// Delete the oldest logs so that, with the one about to be created, `keep` remain.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut logs: Vec<(u128, _)> = entries
        .flatten()
        .filter_map(|e| Some((log_stamp(e.file_name().to_str()?)?, e.path())))
        .collect();
    logs.sort();
    let excess = (logs.len() + 1).saturating_sub(keep.max(1));
    for (_, path) in logs.into_iter().take(excess) {
        let _ = fs::remove_file(path);
    }
}

/// Start the per-launch log `padvibe_<epoch_ms>.log` in `logs_dir`, keeping the newest `keep`.
/// Every line goes straight to the file (no buffering), so a crash loses nothing.
pub fn init(logs_dir: &Path, keep: usize) -> Guard {
    let _ = fs::create_dir_all(logs_dir);
    prune(logs_dir, keep);
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let file: Arc<File> = Arc::new(
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(logs_dir.join(format!("padvibe_{ms}.log")))
            .expect("cannot open log file"),
    );

    // try_init: a second init in one process (tests) keeps the first subscriber.
    let _ = tracing_subscriber::fmt()
        .with_writer(file.clone())
        .with_ansi(false)
        .try_init();

    let previous = std::panic::take_hook();
    let panic_file = file.clone();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let _ = writeln!(&*panic_file, "PANIC {info}\nstack backtrace:\n{backtrace}");
        previous(info);
    }));

    // ponytail: heartbeat only says it is alive; memory/engine/API stats arrive with those tasks.
    let (stop, rx) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        while rx.recv_timeout(HEARTBEAT) == Err(RecvTimeoutError::Timeout) {
            tracing::info!("heartbeat");
        }
    });
    tracing::info!("PadVibe {} started", env!("CARGO_PKG_VERSION"));
    Guard { _stop_heartbeat: stop }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Mutex;

    // init installs a process-global panic hook; keep the tests from racing on it.
    static LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn keeps_newest_30_logs() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        for n in 1..=35 {
            fs::write(dir.path().join(format!("padvibe_{n}.log")), "x").unwrap();
        }
        let _guard = init(dir.path(), 30);
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 30);
        names.sort();
        assert!(!names.contains(&"padvibe_6.log".to_string()));
        assert!(names.contains(&"padvibe_7.log".to_string()));
        assert!(names.contains(&"padvibe_35.log".to_string()));
    }

    #[test]
    fn panic_hook_writes_backtrace() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let _guard = init(dir.path(), 30);
        let _ = std::panic::catch_unwind(|| panic!("boom-from-test"));
        let log = fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap().path();
        let text = fs::read_to_string(log).unwrap();
        assert!(text.contains("boom-from-test"), "log was: {text}");
        assert!(text.contains("stack backtrace") || text.contains("backtrace"));
    }
}
