//! Clone 360 desktop binary: sets up logging and the native window, then hands control to
//! `c360_ui`.

// No console window behind the app on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

/// The app icon, shared with the Linux desktop entry and the AppImage.
const ICON_PNG: &[u8] = include_bytes!("../../../packaging/icon-256.png");

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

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

    eframe::run_native(
        c360_ui::APP_NAME,
        options,
        Box::new(|cc| {
            let mut app = c360_ui::Clone360App::new(cc)?;
            // `clone-360 part.c360`, as the desktop entry and file managers call it.
            // Skips flags such as macOS's `-psn_…` process serial number.
            let file = std::env::args_os()
                .skip(1)
                .find(|a| !a.to_string_lossy().starts_with('-'));
            if let Some(path) = file {
                app.open_on_start(path.into());
            }
            Ok(Box::new(app))
        }),
    )
}
