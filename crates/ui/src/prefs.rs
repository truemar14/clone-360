//! User preferences and where they live on disk.
//!
//! Preferences are a small TOML file in the platform's configuration directory:
//!
//! | Platform | Path |
//! |---|---|
//! | Linux, BSD | `$XDG_CONFIG_HOME/clone-360/preferences.toml` (default `~/.config/...`) |
//! | macOS | `~/Library/Application Support/io.github.truemar14.Clone360/preferences.toml` |
//! | Windows | `%APPDATA%\io.github.truemar14.Clone360\config\preferences.toml` |
//!
//! Window position and size, panel widths and dialog positions are stored separately by
//! eframe's persistence in the platform data directory.
//!
//! Paths are computed here rather than with the `directories` crate, whose `dirs-sys`
//! dependency pulls in an MPL-2.0 crate that `deny.toml` does not allow.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::ThemeChoice;
use crate::units::LengthUnit;

/// Reverse-DNS application id, shared with the desktop file and Flatpak manifest.
pub const APP_ID: &str = "io.github.truemar14.Clone360";

/// Smallest and largest UI scale offered.
pub const UI_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.5..=3.0;

/// Which panels are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelPrefs {
    /// Browser tree.
    pub browser: bool,
    /// Timeline.
    pub timeline: bool,
    /// Comments panel.
    pub comments: bool,
    /// Data panel.
    pub data: bool,
}

impl Default for PanelPrefs {
    fn default() -> Self {
        Self {
            browser: true,
            timeline: true,
            comments: false,
            data: false,
        }
    }
}

/// Everything the user can set in Preferences, plus remembered UI state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Light, dark or system theme.
    pub theme: ThemeChoice,
    /// UI zoom on top of the monitor's scale factor (1.0 = 100 %).
    pub ui_scale: f32,
    /// Length unit for new designs.
    pub default_units: LengthUnit,
    /// Panel visibility.
    pub panels: PanelPrefs,
    /// Minutes between autosaves of unsaved work; 0 turns autosave off.
    pub autosave_minutes: u32,
    /// Recently run command ids, newest first.
    pub recent_commands: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::Light,
            ui_scale: 1.0,
            default_units: LengthUnit::Mm,
            panels: PanelPrefs::default(),
            autosave_minutes: crate::recovery::DEFAULT_MINUTES,
            recent_commands: Vec::new(),
        }
    }
}

/// Why preferences could not be saved.
#[derive(Debug, thiserror::Error)]
pub enum PrefsError {
    /// No home or configuration directory could be determined.
    #[error("no configuration directory for this platform")]
    NoConfigDir,
    /// Writing the file failed.
    #[error("writing {path}: {source}")]
    Io {
        /// File being written.
        path: PathBuf,
        /// Underlying error.
        source: std::io::Error,
    },
    /// Serialisation failed.
    #[error("encoding preferences: {0}")]
    Encode(#[from] toml::ser::Error),
}

impl Preferences {
    /// Number of recent commands remembered.
    pub const RECENT_LIMIT: usize = 10;

    /// Clamp out-of-range values from a hand-edited file.
    pub fn sanitized(mut self) -> Self {
        self.ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale
                .clamp(*UI_SCALE_RANGE.start(), *UI_SCALE_RANGE.end())
        } else {
            1.0
        };
        self.recent_commands.truncate(Self::RECENT_LIMIT);
        self.autosave_minutes = self.autosave_minutes.min(crate::recovery::MAX_MINUTES);
        self
    }

    /// Move `command` to the front of the recent list.
    pub fn note_recent(&mut self, command: &str) {
        self.recent_commands.retain(|c| c != command);
        self.recent_commands.insert(0, command.to_owned());
        self.recent_commands.truncate(Self::RECENT_LIMIT);
    }

    /// Load from `path`. A missing file gives defaults; an unreadable or invalid one is
    /// logged and also gives defaults, so a bad file never stops the app from starting.
    pub fn load_from(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                log::warn!(
                    "could not read {}: {e}; using default preferences",
                    path.display()
                );
                return Self::default();
            }
        };
        match toml::from_str::<Self>(&text) {
            Ok(prefs) => prefs.sanitized(),
            Err(e) => {
                log::warn!("ignoring invalid {}: {e}", path.display());
                Self::default()
            }
        }
    }

    /// Write to `path`, creating parent directories. The file is replaced atomically.
    pub fn save_to(&self, path: &Path) -> Result<(), PrefsError> {
        let io = |source| PrefsError::Io {
            path: path.to_owned(),
            source,
        };
        let text = toml::to_string_pretty(self)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).map_err(io)?;
        std::fs::rename(&tmp, path).map_err(io)
    }

    /// Load from [`default_path`], or defaults if there is none.
    pub fn load() -> Self {
        default_path().map_or_else(Self::default, |p| Self::load_from(&p))
    }

    /// Save to [`default_path`].
    pub fn save(&self) -> Result<(), PrefsError> {
        let path = default_path().ok_or(PrefsError::NoConfigDir)?;
        self.save_to(&path)
    }
}

/// The per-user configuration directory for Clone 360 on this platform.
pub fn config_dir() -> Option<PathBuf> {
    let env = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    config_dir_for(
        std::env::consts::OS,
        std::env::home_dir(),
        env("XDG_CONFIG_HOME"),
        env("APPDATA"),
    )
}

/// [`config_dir`] with its inputs made explicit, for testing every platform anywhere.
fn config_dir_for(
    os: &str,
    home: Option<PathBuf>,
    xdg_config_home: Option<PathBuf>,
    appdata: Option<PathBuf>,
) -> Option<PathBuf> {
    match os {
        "macos" => Some(home?.join("Library/Application Support").join(APP_ID)),
        "windows" => Some(appdata?.join(APP_ID).join("config")),
        _ => Some(
            xdg_config_home
                .or_else(|| home.map(|h| h.join(".config")))?
                .join("clone-360"),
        ),
    }
}

/// Full path of the preferences file.
pub fn default_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("preferences.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("c360-prefs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn round_trip() {
        let dir = temp_dir("round-trip");
        let path = dir.join("nested/preferences.toml");
        let mut prefs = Preferences {
            theme: ThemeChoice::Dark,
            ui_scale: 1.25,
            default_units: LengthUnit::In,
            ..Default::default()
        };
        prefs.panels.comments = true;
        prefs.note_recent("extrude");
        prefs.save_to(&path).unwrap();
        assert_eq!(Preferences::load_from(&path), prefs);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_or_bad_files_give_defaults() {
        let dir = temp_dir("bad");
        let path = dir.join("preferences.toml");
        assert_eq!(Preferences::load_from(&path), Preferences::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "theme = 42").unwrap();
        assert_eq!(Preferences::load_from(&path), Preferences::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn partial_files_keep_defaults_and_clamp() {
        let prefs: Preferences =
            toml::from_str("ui_scale = 40.0\n[panels]\ncomments = true").unwrap();
        let prefs = prefs.sanitized();
        assert_eq!(prefs.ui_scale, 3.0);
        assert!(prefs.panels.comments);
        assert!(prefs.panels.browser, "unspecified fields keep defaults");
        assert_eq!(prefs.theme, ThemeChoice::Light);
    }

    #[test]
    fn recent_list_is_bounded_and_deduplicated() {
        let mut prefs = Preferences::default();
        for i in 0..15 {
            prefs.note_recent(&format!("c{i}"));
        }
        prefs.note_recent("c10");
        assert_eq!(prefs.recent_commands.len(), Preferences::RECENT_LIMIT);
        assert_eq!(prefs.recent_commands[0], "c10");
        assert_eq!(
            prefs.recent_commands.iter().filter(|c| *c == "c10").count(),
            1
        );
    }

    #[test]
    fn platform_paths() {
        let home = Some(PathBuf::from("/home/ada"));
        assert_eq!(
            config_dir_for("linux", home.clone(), None, None),
            Some(PathBuf::from("/home/ada/.config/clone-360"))
        );
        assert_eq!(
            config_dir_for("linux", home.clone(), Some("/xdg".into()), None),
            Some(PathBuf::from("/xdg/clone-360"))
        );
        assert_eq!(
            config_dir_for("macos", Some("/Users/ada".into()), None, None),
            Some(PathBuf::from("/Users/ada/Library/Application Support").join(APP_ID))
        );
        assert_eq!(
            config_dir_for(
                "windows",
                None,
                None,
                Some(PathBuf::from("C:/Users/ada/AppData/Roaming"))
            ),
            Some(
                PathBuf::from("C:/Users/ada/AppData/Roaming")
                    .join(APP_ID)
                    .join("config")
            )
        );
        assert_eq!(config_dir_for("windows", home, None, None), None);
        assert_eq!(config_dir_for("linux", None, None, None), None);
    }
}
