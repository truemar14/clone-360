//! Where logs and crash reports go.
//!
//! | Platform | Logs | Crash reports |
//! |---|---|---|
//! | Linux, BSD | `$XDG_STATE_HOME/clone-360/logs` (default `~/.local/state/...`) | `.../clone-360/crashes` |
//! | macOS | `~/Library/Logs/io.github.truemar14.Clone360` | `.../crashes` |
//! | Windows | `%LOCALAPPDATA%\io.github.truemar14.Clone360\logs` | `...\crashes` |
//!
//! `C360_LOG_DIR` overrides the base folder on every platform (logs and crashes go in
//! `logs/` and `crashes/` under it), which tests and sandboxed packages use.

use std::path::PathBuf;

use c360_ui::prefs::APP_ID;

/// Log folder and crash report folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticDirs {
    /// Holds `clone-360.log` and its rotated predecessors.
    pub logs: PathBuf,
    /// Holds `crash-*.txt` reports.
    pub crashes: PathBuf,
}

impl DiagnosticDirs {
    /// The folders for this user on this platform, or `None` without a home directory.
    pub fn for_user() -> Option<Self> {
        let env = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        if let Some(base) = env("C360_LOG_DIR") {
            return Some(Self::under(base));
        }
        dirs_for(
            std::env::consts::OS,
            std::env::home_dir(),
            env("XDG_STATE_HOME"),
            env("LOCALAPPDATA"),
        )
    }

    fn under(base: PathBuf) -> Self {
        Self {
            logs: base.join("logs"),
            crashes: base.join("crashes"),
        }
    }
}

/// [`DiagnosticDirs::for_user`] with its inputs explicit, to test every platform anywhere.
fn dirs_for(
    os: &str,
    home: Option<PathBuf>,
    xdg_state_home: Option<PathBuf>,
    local_app_data: Option<PathBuf>,
) -> Option<DiagnosticDirs> {
    match os {
        "macos" => {
            // Console.app lists ~/Library/Logs, so logs go straight in the app's folder.
            let logs = home?.join("Library/Logs").join(APP_ID);
            Some(DiagnosticDirs {
                crashes: logs.join("crashes"),
                logs,
            })
        }
        "windows" => Some(DiagnosticDirs::under(local_app_data?.join(APP_ID))),
        _ => Some(DiagnosticDirs::under(
            xdg_state_home
                .or_else(|| home.map(|h| h.join(".local/state")))?
                .join("clone-360"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_dirs() {
        let linux = dirs_for("linux", Some("/home/ada".into()), None, None).unwrap();
        assert_eq!(
            linux.logs,
            PathBuf::from("/home/ada/.local/state/clone-360/logs")
        );
        assert_eq!(
            linux.crashes,
            PathBuf::from("/home/ada/.local/state/clone-360/crashes")
        );
        let xdg = dirs_for("linux", Some("/home/ada".into()), Some("/s".into()), None).unwrap();
        assert_eq!(xdg.logs, PathBuf::from("/s/clone-360/logs"));

        let mac = dirs_for("macos", Some("/Users/ada".into()), None, None).unwrap();
        assert_eq!(
            mac.logs,
            PathBuf::from("/Users/ada/Library/Logs").join(APP_ID)
        );
        assert_eq!(mac.crashes, mac.logs.join("crashes"));

        let win = dirs_for(
            "windows",
            None,
            None,
            Some("C:/Users/ada/AppData/Local".into()),
        )
        .unwrap();
        assert_eq!(
            win.logs,
            PathBuf::from("C:/Users/ada/AppData/Local")
                .join(APP_ID)
                .join("logs")
        );

        assert_eq!(dirs_for("windows", Some("/h".into()), None, None), None);
        assert_eq!(dirs_for("linux", None, None, None), None);
    }
}
