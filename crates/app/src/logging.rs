//! Logging to stderr and to a log file, with the last lines kept in memory for crash
//! reports.
//!
//! Each run writes `clone-360.log` in the log folder (see [`crate::paths`]); the previous
//! [`KEEP_OLD`] runs are kept as `clone-360.1.log` (newest) to `clone-360.N.log`. `RUST_LOG`
//! sets the level as usual for `env_logger` (default `info`, and `warn` for the noisy
//! graphics and windowing crates).

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Name of the current log file.
pub const LOG_NAME: &str = "clone-360.log";
/// How many previous logs are kept.
pub const KEEP_OLD: usize = 4;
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

/// Rotate old logs and create a fresh one in `dir`.
fn open_log(dir: &Path) -> std::io::Result<(File, PathBuf)> {
    std::fs::create_dir_all(dir)?;
    rotate(dir, KEEP_OLD);
    let path = dir.join(LOG_NAME);
    Ok((File::create(&path)?, path))
}

/// `clone-360.log` → `clone-360.1.log` → … → `clone-360.<keep>.log`, dropping the oldest.
fn rotate(dir: &Path, keep: usize) {
    let numbered = |n: usize| dir.join(format!("clone-360.{n}.log"));
    if keep == 0 {
        return;
    }
    let _ = std::fs::remove_file(numbered(keep));
    for n in (1..keep).rev() {
        let _ = std::fs::rename(numbered(n), numbered(n + 1));
    }
    let _ = std::fs::rename(dir.join(LOG_NAME), numbered(1));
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
    fn rotation_keeps_the_newest() {
        let dir = std::env::temp_dir().join(format!("c360-log-rotate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for run in 0..6 {
            rotate(&dir, 3);
            std::fs::write(dir.join(LOG_NAME), format!("run {run}")).unwrap();
        }
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!(read(LOG_NAME), "run 5");
        assert_eq!(read("clone-360.1.log"), "run 4");
        assert_eq!(read("clone-360.3.log"), "run 2");
        assert!(!dir.join("clone-360.4.log").exists());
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
