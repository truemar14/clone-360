//! UI: the application shell built on egui (via eframe).
//!
//! Toolbars, the browser tree, the timeline, property panels, dialogs and the
//! interactive 3D viewport widget. The viewport itself is drawn by `render` through an
//! egui-wgpu paint callback, so egui panels overlay a native wgpu scene in one render pass.
//!
//! Why egui: immediate-mode UI keeps CAD tool state (active command, previews, hover
//! highlights) in plain Rust structs instead of a retained widget tree; it integrates with
//! wgpu out of the box; and it runs identically on Linux (X11 and Wayland), Windows and
//! macOS. See `docs/ARCHITECTURE.md`.
//!
//! # API direction
//!
//! - [`Clone360App`] implements `eframe::App`; `app` only constructs and runs it.
//! - Commands (extrude, fillet, ...) are UI state machines that end by submitting a
//!   `model` command, so every edit is undoable.
//! - No modeling logic lives here.

use std::sync::Arc;

use c360_model::Document;
use c360_render::ViewportRenderer;
use egui_wgpu::wgpu;

/// Window title and branding.
pub const APP_NAME: &str = "Clone 360";

/// The root application state.
#[derive(Debug)]
pub struct Clone360App {
    document: Document,
}

impl Clone360App {
    /// Build the app, registering GPU resources with the eframe wgpu renderer.
    ///
    /// Returns an error if eframe was not started with the wgpu backend.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        let render_state = cc
            .wgpu_render_state
            .as_ref()
            .ok_or("Clone 360 requires the wgpu renderer")?;
        let viewport = ViewportRenderer::new(&render_state.device, render_state.target_format, 1);
        render_state
            .renderer
            .write()
            .callback_resources
            .insert(Arc::new(viewport));
        Ok(Self {
            document: Document::new(),
        })
    }
}

impl eframe::App for Clone360App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("menu_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(APP_NAME);
                ui.separator();
                ui.label(format!("{} features", self.document.timeline().len()));
            });
        });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let rect = ui.max_rect();
                ui.painter().add(egui_wgpu::Callback::new_paint_callback(
                    rect,
                    ViewportCallback,
                ));
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    APP_NAME,
                    egui::FontId::proportional(32.0),
                    egui::Color32::from_gray(60),
                );
            });
    }
}

/// Paint callback that draws the wgpu viewport behind egui's widgets.
struct ViewportCallback;

impl egui_wgpu::CallbackTrait for ViewportCallback {
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(viewport) = resources.get::<Arc<ViewportRenderer>>() {
            viewport.paint(render_pass);
        }
    }
}
