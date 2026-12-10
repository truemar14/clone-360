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
//!
//! # Modules
//!
//! - [`shell`]: the Fusion-style layout around the viewport (toolbar, browser, timeline,
//!   navigation bar, command dialog, status bar).
//! - [`command`]: command specs, the [`command::Command`] trait and command dialogs.
//! - [`selection`]: selection filter, hover and selection sets shared with the viewport.
//! - [`theme`] and [`icons`]: Fusion's light and dark themes and the Phosphor icon font.
//! - [`design`]: the panels' read-only projection of the document and its regeneration.
//! - [`scene_sync`]: keeps the viewport's render scene in step with the document.

pub mod command;
pub mod design;
pub mod icons;
pub mod prefs;
pub mod scene_sync;
pub mod selection;
pub mod shell;
pub mod theme;
pub mod units;

mod viewport;

use c360_model::Document;
pub use viewport::{ViewportPanel, ViewportResponse};

use crate::scene_sync::SceneSync;
use crate::selection::PickMode;
pub use shell::Shell;

/// Window title and branding.
pub const APP_NAME: &str = "Clone 360";

/// The root application state.
#[derive(Debug)]
pub struct Clone360App {
    shell: Shell,
    viewport: ViewportPanel,
    scene: SceneSync,
    ctx: egui::Context,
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
        let mut shell = Shell::default();
        theme::apply(&cc.egui_ctx, shell.theme);
        let prefs = prefs::Preferences::load();
        shell.apply_preferences(&cc.egui_ctx, &prefs);
        shell.mark_preferences_saved(prefs);
        Ok(Self {
            shell,
            viewport: ViewportPanel::new(render_state),
            scene: SceneSync::default(),
            ctx: cc.egui_ctx.clone(),
        })
    }

    /// The document being edited.
    pub fn document(&self) -> &Document {
        &self.shell.document
    }

    /// Replace the document (File › New or Open): drops any running command and the
    /// selection, and regenerates.
    pub fn replace_document(&mut self, document: Document, name: &str) {
        self.shell.replace_document(document, name);
    }

    /// Turn a viewport click into a selection change.
    fn handle_click(&mut self, hit: Option<c360_render::PickHit>, toggle: bool) {
        let filter = self.shell.selection.filter();
        let entity = hit.and_then(|h| self.scene.entity(h.item, filter));
        let selection = &mut self.shell.selection;
        match entity {
            Some(e) => {
                let mode = if toggle {
                    PickMode::Toggle
                } else {
                    PickMode::Replace
                };
                selection.pick(e, mode);
            }
            None if !toggle => selection.clear(),
            None => {}
        }
    }
}

impl eframe::App for Clone360App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.shell.sync();
        self.shell.show_panels(ui);
        if self
            .scene
            .update(&mut self.viewport.scene_mut(), &self.shell)
        {
            ui.ctx().request_repaint();
        }
        let viewport = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.viewport.show(ui));
        let response = viewport.inner;
        if let Some((hit, toggle)) = response.click {
            self.handle_click(hit, toggle);
        }
        self.scene.sync_selection(
            &mut self.viewport.scene_mut(),
            &self.shell,
            response.response.hovered(),
        );
        self.shell.show_overlays(ui.ctx(), viewport.response.rect);
        // The navigation bar is drawn over the viewport, after it, so its changes reach the
        // camera here and show on the next frame, which is requested right away.
        let mut changed = self.viewport.apply_view_settings(&self.shell.view);
        if let Some(request) = self.shell.take_view_request() {
            let size = viewport.response.rect.size() * ui.ctx().pixels_per_point();
            self.viewport.handle_view_request(request, size);
            changed = true;
        }
        if changed {
            ui.ctx().request_repaint();
        }
    }

    /// Called periodically and on exit when eframe persistence is on; writes
    /// preferences only if they changed.
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        self.shell.save_preferences(&self.ctx);
    }

    fn on_exit(&mut self) {
        self.shell.save_preferences(&self.ctx);
    }
}
