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
//! - [`diagnostics`]: build, GPU and windowing details for About, logs and crash reports.
//! - [`scene_sync`]: keeps the viewport's render scene in step with the document.
//! - [`file`]: New, Open, Save, Save As and the unsaved-changes prompt (`.c360` files).
//! - [`export`]: mesh export (STL, OBJ, 3MF) and Insert Mesh.
//! - [`recovery`]: autosave and recovering unsaved work after a crash.

pub mod command;
pub mod design;
pub mod diagnostics;
pub mod export;
pub mod file;
pub mod icons;
pub mod inspect;
pub mod link;
pub mod prefs;
pub mod recovery;
pub mod scene_sync;
pub mod selection;
pub mod shell;
pub mod sketch;
pub mod theme;
pub mod units;

mod viewport;

use std::path::PathBuf;

use c360_model::Document;
pub use viewport::{ViewportPanel, ViewportResponse, WindowPick};

use crate::scene_sync::SceneSync;
use crate::selection::{PickMode, SelectionFilter};
pub use shell::Shell;

/// Window title and branding.
pub const APP_NAME: &str = "Clone 360";

/// The root application state.
#[derive(Debug)]
pub struct Clone360App {
    file: file::FileState,
    /// The window title last sent, so it is only sent on change.
    title: String,
    shell: Shell,
    viewport: ViewportPanel,
    scene: SceneSync,
    ctx: egui::Context,
    /// The scene epoch and selection state the viewport's draggable set was built for.
    draggable_for: Option<(u64, bool)>,
    /// Recovery data written while the design has unsaved changes.
    autosave: recovery::Autosave,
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
        record_graphics(cc, render_state);
        let mut shell = Shell::default();
        theme::apply(&cc.egui_ctx, shell.theme);
        let prefs = prefs::Preferences::load();
        shell.apply_preferences(&cc.egui_ctx, &prefs);
        let autosave =
            recovery::Autosave::new(recovery::RecoveryStore::for_user(), prefs.autosave_minutes);
        shell.mark_preferences_saved(prefs);
        Ok(Self {
            file: file::FileState::new(&shell.document),
            title: String::new(),
            shell,
            viewport: ViewportPanel::new(render_state),
            scene: SceneSync::default(),
            ctx: cc.egui_ctx.clone(),
            draggable_for: None,
            autosave,
        })
    }

    /// Move a component with a left drag in the viewport.
    fn handle_drag(&mut self, drag: viewport::BodyDrag) {
        use c360_core_math::{Point3, Vector3};
        let point = |p: c360_render::glam::DVec3| Point3::new(p.x, p.y, p.z);
        let vector = |v: c360_render::glam::DVec3| Vector3::new(v.x, v.y, v.z);
        match drag {
            viewport::BodyDrag::Start { hit, forward } => {
                if let Some(e) = self.scene.entity(hit.item, SelectionFilter::ALL) {
                    self.shell.begin_drag(e, point(hit.point), vector(forward));
                }
            }
            viewport::BodyDrag::Move {
                ray: (origin, direction),
            } => {
                self.shell.drag_to(point(origin), vector(direction));
            }
            viewport::BodyDrag::End => self.shell.end_drag(Some(&self.ctx)),
        }
    }

    /// The document being edited.
    pub fn document(&self) -> &Document {
        &self.shell.document
    }

    /// Turn the camera to look straight at a sketch, framing its geometry (or the model,
    /// or a default area around the sketch origin when there is neither).
    fn look_at_sketch(&mut self, id: c360_model::FeatureId, size: egui::Vec2) {
        use c360_render::glam::{DVec2, DVec3};
        let Some(geometry) = self.shell.regen.sketches.get(&id) else {
            return;
        };
        let to = |p: c360_core_math::Point3| DVec3::new(p.x, p.y, p.z);
        // Every curve's extent, not just its points (a circle's points are its centre).
        let mut points: Vec<DVec3> = geometry
            .sketch
            .entities()
            .flat_map(|(e, _)| {
                let mut pts = c360_model::regen::curve_polyline(&geometry.sketch, e);
                pts.extend(geometry.sketch.point(e));
                pts
            })
            .map(|p| to(geometry.to_world(p)))
            .collect();
        let degenerate = {
            let min = points
                .iter()
                .fold(DVec3::splat(f64::INFINITY), |a, p| a.min(*p));
            let max = points
                .iter()
                .fold(DVec3::splat(f64::NEG_INFINITY), |a, p| a.max(*p));
            !(max - min).max_element().is_finite() || (max - min).max_element() < 1e-3
        };
        if degenerate {
            let scene = self.viewport.scene().bounds();
            points = match scene {
                Some(b) => vec![b.min, b.max],
                None => [(-50.0, -50.0), (50.0, 50.0)]
                    .into_iter()
                    .map(|(x, y)| to(geometry.to_world(c360_core_math::Point2::new(x, y))))
                    .collect(),
            };
        }
        let min = points
            .iter()
            .fold(DVec3::splat(f64::INFINITY), |a, p| a.min(*p));
        let max = points
            .iter()
            .fold(DVec3::splat(f64::NEG_INFINITY), |a, p| a.max(*p));
        let normal = geometry.frame.z;
        self.viewport.look_at(
            DVec3::new(normal.x, normal.y, normal.z),
            c360_render::Aabb { min, max },
            DVec2::new(f64::from(size.x.max(1.0)), f64::from(size.y.max(1.0))),
        );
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

impl Clone360App {
    /// Open `path` once the window is up (from the command line or a file manager).
    pub fn open_on_start(&mut self, path: PathBuf) {
        // Absolute, so the dialogs start in its folder and messages show where it is.
        let path = std::path::absolute(&path).unwrap_or(path);
        self.shell.request_file(file::FileRequest::OpenPath(path));
    }

    /// Show `document` instead of the current one: drops the open command, selection
    /// and browser state, and regenerates.
    pub fn replace_document(&mut self, document: Document) {
        let name = self.file.display_name();
        self.shell.replace_document(document, &name);
    }

    /// File requests, the unsaved-changes prompt, close requests and the window title.
    fn update_file(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let mut effects = Vec::new();
        // One full comparison per frame, unless a file effect replaced or saved the design.
        let mut unsaved = self.file.is_dirty(&self.shell.document);
        if ctx.input(|i| i.viewport().close_requested()) && !self.file.close_allowed(unsaved) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.shell.request_file(file::FileRequest::Close);
        }
        if let Some(request) = self.shell.take_file_request() {
            let mut dialogs = file::NativeDialogs { frame };
            effects.extend(
                self.file
                    .handle(request, &self.shell.document, &mut dialogs),
            );
        }
        if let Some(request) = self.shell.take_dxf_request()
            && let Some(path) = file::pick_dxf(frame, &request)
        {
            match request {
                file::DxfRequest::Insert => self.shell.insert_dxf(ctx, &path),
                file::DxfRequest::Save { .. } => self.shell.save_sketch_dxf(ctx, &path),
            }
        }
        if let Some(request) = self.shell.take_mesh_file_request()
            && let Some(path) = export::pick_file(frame, &request)
        {
            match request {
                export::MeshFileRequest::Import => self.shell.begin_insert_mesh(ctx, &path),
                export::MeshFileRequest::ImportStep => self.shell.begin_import_step(ctx, &path),
                export::MeshFileRequest::Export {
                    bodies, settings, ..
                } => self.shell.export_to(ctx, &path, &bodies, &settings),
                export::MeshFileRequest::BomCsv { .. } => self.shell.save_bom_csv(ctx, &path),
                export::MeshFileRequest::InsertDesign => self.shell.insert_design(ctx, &path),
            }
        }
        if let Some(answer) = self.file.show(ctx) {
            let mut dialogs = file::NativeDialogs { frame };
            effects.extend(self.file.answer(answer, &self.shell.document, &mut dialogs));
        }
        if self.file.pending_prompt().is_none() && self.file.error().is_none() {
            effects.extend(self.recovery_dialog(ctx, unsaved));
        }
        if !effects.is_empty() {
            ctx.request_repaint();
        }
        let refresh = !effects.is_empty();
        for effect in effects {
            match effect {
                file::Effect::Replace(document) => {
                    self.autosave.reset();
                    self.replace_document(*document);
                }
                file::Effect::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                file::Effect::Message(text) => self.shell.notify(ctx, text),
            }
        }
        // The tab shows the file's name; Save As renames it.
        let name = self.file.display_name();
        if self.shell.document_name != name {
            self.shell.document_name = name.clone();
            self.shell.design.name = name;
        }
        if refresh {
            unsaved = self.file.is_dirty(&self.shell.document);
        }
        self.shell.unsaved = unsaved;
        self.autosave.set_minutes(self.shell.autosave_minutes);
        let name = self.file.display_name();
        let design = recovery::DesignState {
            document: &self.shell.document,
            unsaved,
            path: self.file.path(),
            name: &name,
        };
        if let Some(wait) = self.autosave.tick(design, std::time::Instant::now()) {
            ctx.request_repaint_after(wait);
        }
        let title = self.file.window_title(self.shell.unsaved);
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    /// Offer work left by a window that crashed, and recover or discard it.
    fn recovery_dialog(&mut self, ctx: &egui::Context, unsaved: bool) -> Vec<file::Effect> {
        let action = recovery::show_dialog(ctx, self.autosave.orphans(), !unsaved);
        match action {
            None => Vec::new(),
            Some(recovery::DialogAction::Later) => {
                self.autosave.defer_orphans();
                Vec::new()
            }
            Some(recovery::DialogAction::Discard(i)) => {
                self.autosave.discard(i);
                Vec::new()
            }
            Some(recovery::DialogAction::Recover(i)) => {
                let original = self.autosave.orphans()[i].note.original.clone();
                match self.autosave.recover(i) {
                    Some(Ok(recovered)) => self.file.recovered(recovered, original),
                    Some(Err(e)) => {
                        self.file
                            .show_error(format!("Could not recover this design.\n\n{e}"));
                        Vec::new()
                    }
                    None => Vec::new(),
                }
            }
        }
    }

    /// Set the build and diagnostics details shown in About. If `info` names a crash
    /// report from the previous run, a notice offers to report it.
    #[must_use]
    pub fn with_app_info(mut self, info: diagnostics::AppInfo) -> Self {
        self.shell.set_app_info(info);
        self
    }
}

/// While a Section Analysis is kept on, a chip in the canvas corner removes it.
fn section_chip(ui: &mut egui::Ui, shell: &mut Shell, rect: egui::Rect) {
    if !shell.has_section() || shell.active_command().is_some() {
        return;
    }
    let at = rect.left_top() + egui::vec2(12.0, 12.0);
    egui::Area::new(egui::Id::unique("section-chip"))
        .fixed_pos(at)
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Section Analysis");
                    if ui
                        .button("Remove")
                        .on_hover_text("Stop cutting the view")
                        .clicked()
                    {
                        shell.clear_section();
                    }
                });
            });
        });
}

/// Draw the running command's overlay (Measure's distance, a centre of mass) over the
/// viewport.
fn draw_command_overlay(ui: &egui::Ui, shell: &Shell, panel: &ViewportPanel, rect: egui::Rect) {
    let Some(cmd) = shell.active_command() else {
        return;
    };
    let overlay = cmd.overlay();
    if overlay.is_empty() {
        return;
    }
    let view = sketch::View {
        camera: panel.camera(),
        rect,
        pixels_per_point: ui.ctx().pixels_per_point(),
        primary_navigates: false,
    };
    let painter = ui.painter_at(rect);
    let color = egui::Color32::from_rgb(230, 120, 20);
    for item in overlay {
        match item {
            command::Overlay::Line(a, b) => {
                if let (Some(a), Some(b)) = (view.screen(a), view.screen(b)) {
                    painter.line_segment([a, b], egui::Stroke::new(2.0, color));
                }
            }
            command::Overlay::Point(p) => {
                if let Some(p) = view.screen(p) {
                    painter.circle(p, 4.0, color, egui::Stroke::new(1.5, egui::Color32::WHITE));
                }
            }
        }
    }
}

/// Note which GPU and window system eframe picked, for About and crash reports.
fn record_graphics(cc: &eframe::CreationContext<'_>, render_state: &egui_wgpu::RenderState) {
    use egui_wgpu::wgpu::rwh::HasDisplayHandle as _;
    let windowing = match cc.display_handle() {
        Ok(handle) => diagnostics::windowing_name(&handle.as_raw()),
        Err(e) => {
            log::warn!("no display handle: {e}");
            "unknown"
        }
    };
    diagnostics::set_graphics(diagnostics::GraphicsInfo::new(
        &render_state.adapter.get_info(),
        windowing,
    ));
}

impl eframe::App for Clone360App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.shell.sync();
        self.shell.poll_links(ui.ctx());
        self.shell.show_panels(ui);
        if self
            .scene
            .update(&mut self.viewport.scene_mut(), &self.shell)
        {
            ui.ctx().request_repaint();
        }
        // Section Analysis cuts the view.
        let section = self.shell.section_plane();
        if self.viewport.scene().section != section {
            self.viewport.scene_mut().section = section;
            ui.ctx().request_repaint();
        }
        // Sketch mode uses left drags for its own tools.
        self.viewport.window_select = !self.shell.sketch_owns_viewport()
            && self
                .shell
                .active_command()
                .is_none_or(|c| c.window_selection());
        // Components that a left drag moves, and the joint animation.
        let key = (
            self.shell.scene_epoch(),
            self.viewport.window_select && self.shell.active_command().is_none(),
        );
        if self.draggable_for != Some(key) {
            self.draggable_for = Some(key);
            self.viewport.draggable = if key.1 {
                self.scene.draggable(&self.shell)
            } else {
                Default::default()
            };
        }
        if self.shell.animating() {
            let dt = ui.input(|i| f64::from(i.stable_dt));
            self.shell.tick_motion(dt);
            ui.ctx().request_repaint();
        }
        if self
            .scene
            .apply_motion(&mut self.viewport.scene_mut(), &self.shell)
        {
            ui.ctx().request_repaint();
        }
        let shell = &mut self.shell;
        let panel = &mut self.viewport;
        let scene = &self.scene;
        let viewport = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let response = panel.show(ui);
                draw_command_overlay(ui, shell, panel, response.response.rect);
                section_chip(ui, shell, response.response.rect);
                // Sketch mode draws over the viewport and takes its clicks.
                if shell.sketch_owns_viewport() {
                    let view = sketch::View {
                        camera: panel.camera(),
                        rect: response.response.rect,
                        pixels_per_point: ui.ctx().pixels_per_point(),
                        primary_navigates: panel.primary_navigates(),
                    };
                    // Create Sketch takes a planar body face; Project, faces and edges.
                    let body = response
                        .click
                        .and_then(|(hit, _)| hit)
                        .and_then(|h| scene.entity(h.item, SelectionFilter::ALL))
                        .filter(|e| {
                            matches!(
                                e.kind,
                                selection::EntityKind::Face | selection::EntityKind::Edge
                            )
                        });
                    shell.sketch_frame(
                        ui,
                        &response.response,
                        response.click.is_some(),
                        &view,
                        body,
                    );
                }
                response
            });
        let response = viewport.inner;
        if let Some(drag) = response.drag {
            self.handle_drag(drag);
            ui.ctx().request_repaint();
        }
        if let Some((hit, toggle)) = response.click
            && !self.shell.sketch_owns_viewport()
        {
            self.handle_click(hit, toggle);
        }
        if let Some(window) = response.window
            && !self.shell.sketch_owns_viewport()
        {
            let filter = self.shell.selection.filter();
            let picked =
                self.scene
                    .window_select(&window, self.viewport.camera(), response.size, filter);
            let selection = &mut self.shell.selection;
            if !window.add {
                selection.clear();
            }
            for e in picked {
                selection.pick(e, PickMode::Add);
            }
        }
        self.scene.sync_selection(
            &mut self.viewport.scene_mut(),
            &self.shell,
            response.response.hovered(),
        );
        self.shell.show_overlays(ui.ctx(), viewport.response.rect);
        // A dialog may have changed the design (Insert Mesh); bring the scene up to date
        // before a camera request such as Fit reads its bounds.
        if self
            .scene
            .update(&mut self.viewport.scene_mut(), &self.shell)
        {
            ui.ctx().request_repaint();
        }
        // The navigation bar is drawn over the viewport, after it, so its changes reach the
        // camera here and show on the next frame, which is requested right away.
        let mut changed = self.viewport.apply_view_settings(&self.shell.view);
        if let Some(request) = self.shell.take_view_request() {
            let size = viewport.response.rect.size() * ui.ctx().pixels_per_point();
            match request {
                shell::ViewRequest::LookAtSketch(id) => self.look_at_sketch(id, size),
                other => self.viewport.handle_view_request(other, size),
            }
            changed = true;
        }
        if changed {
            ui.ctx().request_repaint();
        }
        // After the shell, so a File menu click or shortcut is handled in the same frame
        // and the prompt draws on top.
        self.update_file(&ui.ctx().clone(), frame);
    }

    /// Called periodically and on exit when eframe persistence is on; writes
    /// preferences only if they changed.
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        self.shell.save_preferences(&self.ctx);
    }

    fn on_exit(&mut self) {
        self.shell.save_preferences(&self.ctx);
        // A normal exit: unsaved changes were saved or discarded at the prompt.
        self.autosave.close();
    }
}
