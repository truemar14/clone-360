//! Logging to stderr and to a log file, with the last lines kept in memory for crash
//! reports.
//!
//! Each run writes its own `clone-360-<UTC time>-<pid>.log` in the log folder (see
//! [`crate::paths`]), so two copies of the app never share or move each other's file. The
//! newest [`KEEP`] logs are kept. `RUST_LOG` sets the level as usual for `env_logger`
//! (default `info`, and `warn` for the noisy graphics and windowing crates).

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Log files kept, this run's included.
pub const KEEP: usize = 5;
/// Log lines kept in memory for crash reports.
const RECENT_LINES: usize = 200;

/// The open log file, if any.
static FILE: Mutex<Option<File>> = Mutex::new(None);
/// The most recent log lines, oldest first.
static RECENT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Default filter: chatty dependencies log their per-frame details at info.
const DEFAULT_FILTER: &str = "info,wgpu_core=warn,wgpu_hal=warn,naga=warn,winit=warn,\
                              sctk=warn,calloop=warn,zbus=warn,tracing=warn";

/// Start logging. Returns the log file path if one could be opened; otherwise logs go to
/// stderr only, with a warning saying why.
pub fn init(log_dir: Option<&Path>) -> Option<PathBuf> {
    let (path, error) = match log_dir {
        Some(dir) => match open_log(dir) {
            Ok((file, path)) => {
                *lock(&FILE) = Some(file);
                (Some(path), None)
            }
            Err(e) => (None, Some(format!("{}: {e}", dir.display()))),
        },
        None => (None, Some("no home directory".to_owned())),
    };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_FILTER))
        .target(env_logger::Target::Pipe(Box::new(Tee)))
        // The pipe also feeds the file, which must not get colour codes.
        .write_style(env_logger::WriteStyle::Never)
        .init();
    if let Some(error) = error {
        log::warn!("not writing a log file ({error})");
    }
    path
}

/// Create this run's log in `dir` and delete all but the newest [`KEEP`].
fn open_log(dir: &Path) -> std::io::Result<(File, PathBuf)> {
    std::fs::create_dir_all(dir)?;
    let name = format!(
        "clone-360-{}-{}.log",
        crate::clock::file_stamp(crate::clock::unix_now()),
        std::process::id()
    );
    let path = dir.join(name);
    let file = File::create(&path)?;
    prune(dir, KEEP);
    Ok((file, path))
}

/// Delete all but the newest `keep` logs. Names sort by start time.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut logs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("clone-360-") && n.ends_with(".log"))
        })
        .collect();
    logs.sort();
    let excess = logs.len().saturating_sub(keep);
    // A log still open in another running copy may fail to delete on Windows; that is fine.
    for old in &logs[..excess] {
        let _ = std::fs::remove_file(old);
    }
}

/// The last logged lines, oldest first, for a crash report. Never blocks: if the logger is
/// mid-write (or the panic happened inside it) the lines are skipped.
pub fn recent_lines() -> Vec<String> {
    RECENT
        .try_lock()
        .map(|r| r.iter().cloned().collect())
        .unwrap_or_default()
}

/// Append `text` to the log file and stderr without going through `log`, for the panic
/// hook: the logger's own lock might be held by the panicking thread. Never blocks.
pub fn write_raw(text: &str) {
    if let Ok(mut file) = FILE.try_lock()
        && let Some(file) = file.as_mut()
    {
        let _ = file.write_all(text.as_bytes());
        let _ = file.flush();
    }
    let _ = std::io::stderr().write_all(text.as_bytes());
}

/// Lock, ignoring poisoning: a panic elsewhere must not stop logging.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// env_logger's output: stderr, the log file and the in-memory tail. env_logger writes one
/// whole record per call.
#[derive(Debug)]
struct Tee;

impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // stderr may be closed (a desktop launch on Windows has none); that is not an error.
        let _ = std::io::stderr().write_all(buf);
        if let Some(file) = lock(&FILE).as_mut() {
            // Unbuffered, so the file is complete up to a crash.
            let _ = file.write_all(buf);
        }
        let text = String::from_utf8_lossy(buf);
        let mut recent = lock(&RECENT);
        for line in text.lines().filter(|l| !l.is_empty()) {
            if recent.len() == RECENT_LINES {
                recent.pop_front();
            }
            recent.push_back(line.to_owned());
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(file) = lock(&FILE).as_mut() {
            file.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_logs() {
        let dir = std::env::temp_dir().join(format!("c360-log-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for t in 0..6 {
            let name = format!(
                "clone-360-{}-1.log",
                crate::clock::file_stamp(1_000_000 + t)
            );
            std::fs::write(dir.join(name), "").unwrap();
        }
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        let (_file, path) = open_log(&dir).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names.len(), KEEP + 1, "{names:?}");
        assert!(names.contains(&"notes.txt".to_owned()));
        let own = path.file_name().unwrap().to_str().unwrap().to_owned();
        assert!(names.contains(&own), "this run's log is never pruned");
        assert!(
            !names.iter().any(|n| n.contains("T134640")),
            "oldest dropped"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tee_keeps_a_bounded_tail() {
        let mut tee = Tee;
        for i in 0..(RECENT_LINES + 5) {
            tee.write_all(format!("line {i}\n").as_bytes()).unwrap();
        }
        let lines = recent_lines();
        assert_eq!(lines.len(), RECENT_LINES);
        assert_eq!(
            lines.last().map(String::as_str),
            Some(format!("line {}", RECENT_LINES + 4).as_str())
        );
    }
}
