//! Crash reports.
//!
//! A panic hook writes `crash-<UTC time>-<pid>.txt` to the crash folder with the panic
//! message, a backtrace, the system report (version, commit, OS, GPU, window system) and
//! the last log lines, then leaves a `pending` marker naming it. The next start takes the
//! marker and shows a notice offering to report the crash.
//!
//! A startup failure (no usable GPU, no display) is reported the same way, since nothing
//! else would tell a user who launched from a desktop menu what went wrong.
//!
//! Not covered: crashes that are not Rust panics (a segfault in a graphics driver), which
//! end the process before any Rust code runs. The log file still shows what led up to them.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use c360_ui::diagnostics::{self, AppInfo};

use crate::logging;

/// Marker file naming the report the next run should show.
const PENDING: &str = "pending";
/// How many reports are kept.
const KEEP_REPORTS: usize = 20;

static INFO: OnceLock<AppInfo> = OnceLock::new();
static IN_HOOK: AtomicBool = AtomicBool::new(false);

/// Install the panic hook. The default hook still runs afterwards (it prints the message).
pub fn install(info: AppInfo) {
    let _ = INFO.set(info);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        // A panic while writing the report must not recurse.
        if !IN_HOOK.swap(true, Ordering::SeqCst) {
            let thread = std::thread::current();
            let message = format!(
                "panic in thread '{}' at {}:\n{}",
                thread.name().unwrap_or("<unnamed>"),
                panic
                    .location()
                    .map_or_else(|| "<unknown>".to_owned(), ToString::to_string),
                payload_text(panic.payload()),
            );
            let backtrace = std::backtrace::Backtrace::force_capture();
            report(&message, Some(&backtrace.to_string()));
            IN_HOOK.store(false, Ordering::SeqCst);
        }
        default_hook(panic);
    }));
}

/// Write a report for a fatal error that is not a panic, such as a failed startup.
pub fn report_error(message: &str) {
    report(message, None);
}

fn report(message: &str, backtrace: Option<&str>) {
    let Some(info) = INFO.get() else { return };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let text = format_report(info, now, message, backtrace, &logging::recent_lines());
    let written = info
        .crash_dir
        .as_deref()
        .map(|dir| write_report(dir, now, &text));
    let note = match written {
        Some(Ok(path)) => format!("crash report written to {}\n", path.display()),
        Some(Err(e)) => format!("could not write a crash report: {e}\n{text}"),
        None => format!("no crash report folder\n{text}"),
    };
    logging::write_raw(&format!("{message}\n{note}"));
}

/// The text of a crash report.
fn format_report(
    info: &AppInfo,
    unix_secs: u64,
    message: &str,
    backtrace: Option<&str>,
    log_tail: &[String],
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Clone 360 crash report");
    let _ = writeln!(out, "Time:      {} UTC", utc_timestamp(unix_secs));
    out.push_str(&diagnostics::system_report(info));
    if let Some(log) = &info.log_file {
        let _ = writeln!(out, "Log file:  {}", log.display());
    }
    let _ = writeln!(out, "\n{message}");
    if let Some(bt) = backtrace {
        let _ = writeln!(out, "\nBacktrace:\n{bt}");
    }
    if !log_tail.is_empty() {
        let _ = writeln!(out, "\nLast {} log lines:", log_tail.len());
        for line in log_tail {
            let _ = writeln!(out, "{line}");
        }
    }
    out
}

/// Write `text` as a new report in `dir`, mark it pending and prune old reports.
fn write_report(dir: &Path, unix_secs: u64, text: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let stamp = utc_timestamp(unix_secs).replace([':', '-'], "");
    let path = dir.join(format!("crash-{stamp}-{}.txt", std::process::id()));
    std::fs::write(&path, text)?;
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        std::fs::write(dir.join(PENDING), name)?;
    }
    prune(dir, KEEP_REPORTS);
    Ok(path)
}

/// Take the report a previous run left pending, if it still exists. The marker is removed,
/// so the notice shows once.
pub fn take_pending(dir: &Path) -> Option<PathBuf> {
    let marker = dir.join(PENDING);
    let name = std::fs::read_to_string(&marker).ok()?;
    let _ = std::fs::remove_file(&marker);
    let name = name.trim();
    // Only a bare file name in this folder; ignore anything else in the marker.
    if name.is_empty() || Path::new(name).file_name() != Some(name.as_ref()) {
        return None;
    }
    let path = dir.join(name);
    path.is_file().then_some(path)
}

/// Delete all but the newest `keep` reports. Names sort by time.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut reports: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("crash-") && n.ends_with(".txt"))
        })
        .collect();
    reports.sort();
    let excess = reports.len().saturating_sub(keep);
    for old in &reports[..excess] {
        let _ = std::fs::remove_file(old);
    }
}

/// A panic payload as text: `panic!` produces `&str` or `String`.
fn payload_text(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("<non-string panic payload>")
}

/// `2026-12-10T18:30:05` for seconds since the Unix epoch (UTC).
fn utc_timestamp(unix_secs: u64) -> String {
    let days = unix_secs / 86_400;
    let secs = unix_secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// Gregorian date of a day count since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + u64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("c360-crash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn timestamps() {
        assert_eq!(utc_timestamp(0), "1970-01-01T00:00:00");
        assert_eq!(utc_timestamp(951_782_400), "2000-02-29T00:00:00");
        assert_eq!(utc_timestamp(1_796_927_405), "2026-12-10T18:30:05");
    }

    #[test]
    fn report_contents() {
        let info = AppInfo {
            commit: "abc1234".into(),
            log_file: Some("/logs/clone-360.log".into()),
            ..Default::default()
        };
        let text = format_report(
            &info,
            0,
            "panic in thread 'main' at src/lib.rs:1:1:\nboom",
            Some("   0: frame"),
            &["[INFO] started".to_owned()],
        );
        for needle in [
            "Clone 360 crash report",
            "1970-01-01T00:00:00 UTC",
            "abc1234",
            "/logs/clone-360.log",
            "boom",
            "Backtrace:\n   0: frame",
            "Last 1 log lines:\n[INFO] started",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in\n{text}");
        }
    }

    #[test]
    fn pending_report_is_shown_once() {
        let dir = temp_dir("pending");
        assert_eq!(take_pending(&dir), None);
        let path = write_report(&dir, 1_796_927_405, "report").unwrap();
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            format!("crash-20261210T183005-{}.txt", std::process::id())
        );
        assert_eq!(take_pending(&dir), Some(path));
        assert_eq!(take_pending(&dir), None, "the marker is consumed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn marker_cannot_point_outside_the_folder() {
        let dir = temp_dir("escape");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(PENDING), "../../etc/passwd").unwrap();
        assert_eq!(take_pending(&dir), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_reports_are_pruned() {
        let dir = temp_dir("prune");
        for t in 0..5 {
            write_report(&dir, 1_000_000 + t, "r").unwrap();
        }
        std::fs::write(dir.join("notes.txt"), "kept").unwrap();
        prune(&dir, 2);
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(names.iter().any(|n| n.contains("T134644")));
        assert!(names.iter().any(|n| n.contains("T134643")));
        assert!(names.contains(&"notes.txt".to_owned()));
        assert!(names.contains(&PENDING.to_owned()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
