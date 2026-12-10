//! Clone 360 desktop binary: sets up logging, crash reports and the native window, then
//! hands control to `c360_ui`.

// No console window behind the app on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod clock;
mod crash;
mod logging;
mod paths;

use c360_ui::diagnostics::{self, AppInfo};

/// The app icon, shared with the Linux desktop entry and the AppImage.
const ICON_PNG: &[u8] = include_bytes!("../../../packaging/icon-256.png");

/// Set to any value to panic right after the window opens, to check crash reporting.
const TEST_CRASH_VAR: &str = "C360_TEST_CRASH";

fn main() -> eframe::Result {
    let dirs = paths::DiagnosticDirs::for_user();
    let log_file = logging::init(dirs.as_ref().map(|d| d.logs.as_path()));
    let crash_dir = dirs.map(|d| d.crashes);
    let info = AppInfo {
        commit: env!("C360_GIT_COMMIT").to_owned(),
        commit_date: env!("C360_COMMIT_DATE").to_owned(),
        target: env!("C360_TARGET").to_owned(),
        previous_crash: crash_dir.as_deref().and_then(crash::take_pending),
        log_file,
        crash_dir,
        ..AppInfo::default()
    };
    for line in diagnostics::system_report(&info).lines() {
        log::info!("{line}");
    }
    if let Some(report) = &info.previous_crash {
        log::info!("previous run crashed; report at {}", report.display());
    }
    crash::install(info.clone());

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(c360_ui::APP_NAME)
        // Matches the desktop file, so Linux docks group the window under its icon,
        // and names eframe's storage folder for window geometry.
        .with_app_id(c360_ui::prefs::APP_ID)
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([640.0, 400.0]);
    match eframe::icon_data::from_png_bytes(ICON_PNG) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(e) => log::warn!("could not decode the app icon: {e}"),
    }

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport,
        ..Default::default()
    };

    let result = eframe::run_native(
        c360_ui::APP_NAME,
        options,
        Box::new(move |cc| {
            let mut app = c360_ui::Clone360App::new(cc)?.with_app_info(info);
            // `clone-360 part.c360`, as the desktop entry and file managers call it.
            // Skips flags such as macOS's `-psn_…` process serial number.
            let file = std::env::args_os()
                .skip(1)
                .find(|a| !a.to_string_lossy().starts_with('-'));
            if let Some(path) = file {
                app.open_on_start(path.into());
            }
            if std::env::var_os(TEST_CRASH_VAR).is_some() {
                panic!("crash requested by {TEST_CRASH_VAR}");
            }
            Ok(Box::new(app))
        }),
    );
    match &result {
        Ok(()) => log::info!("exited normally"),
        Err(e) => {
            log::error!("could not start: {e}");
            crash::report_error(&format!("Clone 360 could not start: {e}"));
        }
    }
    result
}
