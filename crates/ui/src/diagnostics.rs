//! What the app knows about itself and the machine it runs on: build, graphics and
//! windowing, plus where its log file and crash reports are.
//!
//! The About dialog shows it, the log starts with it, and crash reports include it, so a
//! bug report always says which build failed on which GPU and display server.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where to file issues, from `[workspace.package].repository`.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// License of Clone 360 itself.
pub const LICENSE: &str = env!("CARGO_PKG_LICENSE");

/// The build and the diagnostic files of this run. The binary fills it in (it alone knows
/// its commit and where it put the log) and hands it to [`crate::Clone360App`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInfo {
    /// Version, e.g. `0.1.0`.
    pub version: String,
    /// Short commit hash, `+dirty` if built from a modified tree, or `unknown`.
    pub commit: String,
    /// Date of that commit (YYYY-MM-DD), empty if unknown.
    pub commit_date: String,
    /// Target triple, e.g. `x86_64-unknown-linux-gnu`.
    pub target: String,
    /// `release` or `debug`.
    pub profile: &'static str,
    /// This run's log file, if one could be opened.
    pub log_file: Option<PathBuf>,
    /// Folder crash reports are written to.
    pub crash_dir: Option<PathBuf>,
    /// The report left by a crash in the previous run, shown once at startup.
    pub previous_crash: Option<PathBuf>,
}

impl Default for AppInfo {
    fn default() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            commit: "unknown".to_owned(),
            commit_date: String::new(),
            target: String::new(),
            profile: if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
            log_file: None,
            crash_dir: None,
            previous_crash: None,
        }
    }
}

impl AppInfo {
    /// `0.1.0 (abc1234 2026-12-10)`, or just the version when the commit is unknown.
    pub fn version_line(&self) -> String {
        match (self.commit.as_str(), self.commit_date.as_str()) {
            ("unknown" | "", _) => self.version.clone(),
            (commit, "") => format!("{} ({commit})", self.version),
            (commit, date) => format!("{} ({commit} {date})", self.version),
        }
    }
}

/// The graphics adapter and window system the app ended up on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphicsInfo {
    /// Adapter name, e.g. `AMD Radeon RX 7600 (RADV NAVI33)`.
    pub adapter: String,
    /// Graphics API: Vulkan, Metal, Dx12 or Gl.
    pub backend: String,
    /// Discrete, integrated, virtual or CPU (software) GPU.
    pub device_type: String,
    /// Driver name and version, as reported by the driver.
    pub driver: String,
    /// Wayland, X11, Windows or macOS.
    pub windowing: String,
}

impl GraphicsInfo {
    /// Describe `adapter` running under `windowing`.
    pub fn new(adapter: &egui_wgpu::wgpu::AdapterInfo, windowing: &str) -> Self {
        let driver = match (adapter.driver.trim(), adapter.driver_info.trim()) {
            ("", "") => "unknown".to_owned(),
            (name, "") | ("", name) => name.to_owned(),
            (name, info) => format!("{name} {info}"),
        };
        Self {
            adapter: adapter.name.clone(),
            backend: format!("{:?}", adapter.backend),
            device_type: format!("{:?}", adapter.device_type),
            driver,
            windowing: windowing.to_owned(),
        }
    }

    /// `AMD Radeon ... (Vulkan, DiscreteGpu)`.
    pub fn adapter_line(&self) -> String {
        format!("{} ({}, {})", self.adapter, self.backend, self.device_type)
    }
}

static GRAPHICS: OnceLock<GraphicsInfo> = OnceLock::new();

/// Record the graphics setup once it is known. Later calls are ignored.
pub fn set_graphics(info: GraphicsInfo) {
    log::info!(
        "graphics: {} on {}, driver {}",
        info.adapter_line(),
        info.windowing,
        info.driver
    );
    let _ = GRAPHICS.set(info);
}

/// The graphics setup, once the window is up.
pub fn graphics() -> Option<&'static GraphicsInfo> {
    GRAPHICS.get()
}

/// The window system of a native display handle.
pub fn windowing_name(handle: &egui_wgpu::wgpu::rwh::RawDisplayHandle) -> &'static str {
    use egui_wgpu::wgpu::rwh::RawDisplayHandle as H;
    match handle {
        H::Wayland(_) => "Wayland",
        H::Xlib(_) | H::Xcb(_) => "X11",
        H::Windows(_) => "Windows",
        H::AppKit(_) | H::UiKit(_) => "macOS",
        H::Android(_) => "Android",
        H::Web(_) => "Web",
        H::Gbm(_) | H::Drm(_) => "DRM/KMS",
        _ => "other",
    }
}

/// A short description of the operating system: `Linux (Fedora 41) x86_64`.
pub fn os_description() -> String {
    let mut os = match std::env::consts::OS {
        "linux" => "Linux".to_owned(),
        "macos" => "macOS".to_owned(),
        "windows" => "Windows".to_owned(),
        other => other.to_owned(),
    };
    if let Some(name) = linux_distribution() {
        let _ = write!(os, " ({name})");
    }
    let _ = write!(os, " {}", std::env::consts::ARCH);
    os
}

/// `PRETTY_NAME` from os-release, on Linux.
fn linux_distribution() -> Option<String> {
    if std::env::consts::OS != "linux" {
        return None;
    }
    ["/etc/os-release", "/usr/lib/os-release"]
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| pretty_name(&text))
}

fn pretty_name(os_release: &str) -> Option<String> {
    os_release.lines().find_map(|line| {
        let value = line.strip_prefix("PRETTY_NAME=")?;
        let value = value.trim().trim_matches('"').trim_matches('\'');
        (!value.is_empty()).then(|| value.to_owned())
    })
}

/// On Linux, the session the desktop says it runs (`XDG_SESSION_TYPE`) and which display
/// variables are set, so a report shows when X11 was used inside a Wayland session.
fn session_description() -> Option<String> {
    if !matches!(
        std::env::consts::OS,
        "linux" | "freebsd" | "openbsd" | "netbsd"
    ) {
        return None;
    }
    let var = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    let mut parts = vec![format!(
        "session {}",
        var("XDG_SESSION_TYPE").unwrap_or_else(|| "unset".to_owned())
    )];
    if let Some(desktop) = var("XDG_CURRENT_DESKTOP") {
        parts.push(desktop);
    }
    for name in ["WAYLAND_DISPLAY", "DISPLAY"] {
        if let Some(value) = var(name) {
            parts.push(format!("{name}={value}"));
        }
    }
    if let Some(backend) = var("WINIT_UNIX_BACKEND") {
        parts.push(format!("WINIT_UNIX_BACKEND={backend}"));
    }
    Some(parts.join(", "))
}

/// Plain-text system information: for "Copy system info", the log header and crash
/// reports. One `key: value` per line.
pub fn system_report(info: &AppInfo) -> String {
    let mut out = String::new();
    let mut line = |key: &str, value: &str| {
        let _ = writeln!(out, "{key:<10} {value}");
    };
    line("Version:", &info.version_line());
    if !info.target.is_empty() {
        line("Build:", &format!("{} {}", info.target, info.profile));
    }
    line("OS:", &os_description());
    if let Some(session) = session_description() {
        line("Session:", &session);
    }
    match graphics() {
        Some(g) => {
            line("Windowing:", &g.windowing);
            line("GPU:", &g.adapter_line());
            line("Driver:", &g.driver);
        }
        None => line("GPU:", "not initialised yet"),
    }
    out
}

/// A GitHub "new issue" link with the system report filled in. `crash` asks the reporter
/// to attach the crash report.
pub fn issue_url(info: &AppInfo, crash: bool) -> String {
    let mut body =
        String::from("**What happened?**\n\n\n**Steps to reproduce**\n\n\n**System**\n```\n");
    body.push_str(&system_report(info));
    body.push_str("```\n");
    if crash {
        body.push_str("\nPlease attach the crash report file.\n");
    }
    format!("{REPOSITORY}/issues/new?body={}", percent_encode(&body))
}

/// Percent-encode everything except RFC 3986 unreserved characters.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Show `path` (a folder, or the folder holding a file) in the system file manager.
pub fn reveal(path: &Path) -> std::io::Result<()> {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let program = match std::env::consts::OS {
        "macos" => "open",
        "windows" => "explorer",
        _ => "xdg-open",
    };
    // Spawned, not waited on: the file manager may keep running, and a Windows Explorer
    // exit code is 1 even on success. Reap it on a thread so no zombie is left behind.
    let mut child = std::process::Command::new(program).arg(dir).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_line_formats() {
        let mut info = AppInfo {
            version: "0.1.0".into(),
            ..Default::default()
        };
        assert_eq!(info.version_line(), "0.1.0");
        info.commit = "abc1234".into();
        assert_eq!(info.version_line(), "0.1.0 (abc1234)");
        info.commit_date = "2026-12-10".into();
        assert_eq!(info.version_line(), "0.1.0 (abc1234 2026-12-10)");
    }

    #[test]
    fn reads_pretty_name() {
        let text = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.5 LTS\"\nID=ubuntu\n";
        assert_eq!(pretty_name(text).as_deref(), Some("Ubuntu 24.04.5 LTS"));
        assert_eq!(pretty_name("ID=arch\n"), None);
        assert_eq!(pretty_name("PRETTY_NAME=''\n"), None);
    }

    #[test]
    fn graphics_info_from_adapter() {
        use egui_wgpu::wgpu::{AdapterInfo, Backend, DeviceType};
        let mut adapter = AdapterInfo::new(DeviceType::Cpu, Backend::Vulkan);
        adapter.name = "llvmpipe (LLVM 19.1.1, 256 bits)".into();
        adapter.driver = "llvmpipe".into();
        adapter.driver_info = "Mesa 25.2.8".into();
        let g = GraphicsInfo::new(&adapter, "Wayland");
        assert_eq!(g.driver, "llvmpipe Mesa 25.2.8");
        assert_eq!(
            g.adapter_line(),
            "llvmpipe (LLVM 19.1.1, 256 bits) (Vulkan, Cpu)"
        );
        adapter.driver.clear();
        adapter.driver_info.clear();
        assert_eq!(GraphicsInfo::new(&adapter, "X11").driver, "unknown");
    }

    #[test]
    fn report_has_version_and_os() {
        let info = AppInfo {
            commit: "abc1234".into(),
            target: "x86_64-unknown-linux-gnu".into(),
            ..Default::default()
        };
        let report = system_report(&info);
        assert!(report.starts_with("Version:"), "{report}");
        assert!(report.contains("abc1234"));
        assert!(report.contains("x86_64-unknown-linux-gnu"));
        assert!(report.contains(std::env::consts::ARCH));
    }

    #[test]
    fn issue_url_is_encoded() {
        let url = issue_url(&AppInfo::default(), false);
        assert!(issue_url(&AppInfo::default(), true).contains("crash%20report"));
        assert!(url.starts_with("https://github.com/truemar14/clone-360/issues/new?body="));
        let query = url.split_once('?').unwrap().1;
        assert!(!query.contains(' ') && !query.contains('\n') && !query.contains('#'));
        assert_eq!(percent_encode("a b/é"), "a%20b%2F%C3%A9");
    }
}
