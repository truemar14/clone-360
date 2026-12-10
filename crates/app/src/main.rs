//! Clone 360 desktop binary: sets up logging and the native window, then hands control to
//! `c360_ui`.

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(c360_ui::APP_NAME)
            // Matches the desktop file, so Linux docks group the window under its icon,
            // and names eframe's storage folder for window geometry.
            .with_app_id(c360_ui::prefs::APP_ID)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0]),
        ..Default::default()
    };

    eframe::run_native(
        c360_ui::APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(c360_ui::Clone360App::new(cc)?))),
    )
}
