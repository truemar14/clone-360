//! The Fusion-style application shell around the viewport.
//!
//! Layout, outside in:
//!
//! ```text
//! ┌ app bar: data panel · file · save · undo/redo · document tab · search · theme · help ┐
//! ├ toolbar: workspace selector │ ribbon tabs / command groups                          ┤
//! ├ data ┬ browser ┬────────────── viewport (render crate) ─────────────┬ comments ┤
//! │      │         │                    [command dialog]                 │          │
//! │      │         │              [navigation bar]                       │          │
//! ├ timeline: ⏮ ◀ ▶ ⏭ │ feature icons … rollback marker                        ⚙ ┤
//! └ status bar: hint · selection · units · zoom                                      ┘
//! ```
//!
//! [`Shell::show_panels`] draws everything that takes space from the viewport;
//! [`Shell::show_overlays`] draws what floats over it, given the viewport rectangle.

mod about;
mod app_bar;
mod browser;
mod command_dialog;
mod dialogs;
mod navbar;
mod palette;
mod side_panels;
mod status_bar;
mod timeline;
mod toolbar;
pub mod widgets;

use c360_kernel::RustKernel;
use c360_model::{Document, Regeneration};

use crate::command::{
    self, Action, Command, CommandContext, CommandSpec, Keymap, RibbonTab, Workspace,
};
use crate::design::{DesignView, NodeStates};
use crate::file::FileRequest;
use crate::prefs::{PanelPrefs, Preferences};
use crate::selection::Selection;
use crate::theme::{self, ThemeChoice};
use crate::units::LengthUnit;

pub use navbar::{NavMode, ViewRequest, ViewSettings, VisualStyle};

/// Which optional panels are open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Panels {
    /// Left browser tree.
    pub browser: bool,
    /// Data panel (project files), left of the browser.
    pub data: bool,
    /// Comments panel on the right.
    pub comments: bool,
    /// Timeline strip.
    pub timeline: bool,
}

impl From<PanelPrefs> for Panels {
    fn from(p: PanelPrefs) -> Self {
        Self {
            browser: p.browser,
            data: p.data,
            comments: p.comments,
            timeline: p.timeline,
        }
    }
}

impl From<Panels> for PanelPrefs {
    fn from(p: Panels) -> Self {
        Self {
            browser: p.browser,
            timeline: p.timeline,
            comments: p.comments,
            data: p.data,
        }
    }
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            browser: true,
            data: false,
            comments: false,
            timeline: true,
        }
    }
}

/// A status-bar message with the time it was posted.
#[derive(Debug, Clone)]
struct Message {
    text: String,
    time: f64,
}

/// All UI state of the shell.
#[derive(Debug)]
pub struct Shell {
    /// The document being edited. Every change goes through its undoable methods.
    pub document: Document,
    /// The last regeneration of `document` (bodies, solved sketches, feature status).
    pub regen: Regeneration,
    /// The panels' view of `document` and `regen`, rebuilt by [`Shell::sync`].
    pub design: DesignView,
    /// Browser eye toggles and expanded rows, kept across rebuilds of `design`.
    pub node_states: NodeStates,
    /// Document name shown in the tab.
    pub document_name: String,
    /// Bumped whenever `design` is rebuilt, so the viewport knows to refresh its scene.
    scene_epoch: u64,
    kernel: RustKernel,
    /// Hover and selection, shared with the viewport.
    pub selection: Selection,
    /// Current workspace.
    pub workspace: Workspace,
    /// Current ribbon tab (ignored while a sketch is active).
    pub tab: RibbonTab,
    /// Open panels.
    pub panels: Panels,
    /// Viewport display settings set by the navigation bar.
    pub view: ViewSettings,
    /// The latest camera request (fit, look at); the viewport takes it with
    /// [`Shell::take_view_request`].
    pending_view: Option<ViewRequest>,
    /// The user's theme choice.
    pub theme: ThemeChoice,
    /// Length unit for new designs.
    pub default_units: LengthUnit,
    /// Keyboard shortcuts.
    pub keymap: Keymap,
    /// Recently run command ids, newest first (ranks the command palette).
    pub recent: Vec<String>,
    /// Preferences as last saved, so unchanged ones are not rewritten.
    saved_prefs: Option<Preferences>,
    /// The design has changes that are not saved to its file (set by the app).
    pub unsaved: bool,
    /// The latest File menu request; the app takes it with [`Shell::take_file_request`].
    file_request: Option<FileRequest>,
    active: Option<Box<dyn Command>>,
    command_error: Option<String>,
    message: Option<Message>,
    browser: browser::BrowserState,
    timeline: timeline::TimelineState,
    side: side_panels::SidePanelState,
    filter_menu_open: bool,
    /// A text field had focus at the end of the last frame. egui drops that focus on
    /// Esc before the frame's widgets run, so this is how Esc knows it belongs to a field.
    typing: bool,
    palette: palette::PaletteState,
    dialogs: dialogs::DialogState,
    about: about::AboutState,
}

impl Default for Shell {
    fn default() -> Self {
        Self::new(Document::new(), "Untitled")
    }
}

impl Shell {
    /// A shell editing `document`.
    pub fn new(document: Document, name: &str) -> Self {
        let kernel = RustKernel;
        let regen = c360_model::regenerate(&document, &kernel);
        let node_states = NodeStates::default();
        let design = DesignView::project(&document, &regen, name, &node_states);
        Self {
            document,
            regen,
            design,
            node_states,
            document_name: name.to_owned(),
            scene_epoch: 1,
            kernel,
            selection: Selection::default(),
            workspace: Workspace::Design,
            tab: RibbonTab::Solid,
            panels: Panels::default(),
            view: ViewSettings::default(),
            pending_view: None,
            theme: ThemeChoice::default(),
            default_units: LengthUnit::Mm,
            keymap: Keymap::default(),
            recent: Vec::new(),
            saved_prefs: None,
            unsaved: false,
            file_request: None,
            active: None,
            command_error: None,
            message: None,
            browser: browser::BrowserState::default(),
            timeline: timeline::TimelineState::default(),
            side: side_panels::SidePanelState::default(),
            filter_menu_open: false,
            typing: false,
            palette: palette::PaletteState::default(),
            dialogs: dialogs::DialogState::default(),
            about: about::AboutState::default(),
        }
    }

    /// Replace the document (File › New or Open): drops the running command, selection
    /// and browser state, and regenerates.
    pub fn replace_document(&mut self, document: Document, name: &str) {
        self.cancel_active();
        self.selection.clear();
        self.document = document;
        self.document_name = name.to_owned();
        self.node_states = NodeStates::default();
        self.regen = Regeneration {
            revision: u64::MAX,
            ..Regeneration::default()
        };
        self.sync();
    }

    /// The kernel used for regeneration.
    pub fn kernel(&self) -> &RustKernel {
        &self.kernel
    }

    /// Changes whenever [`Shell::design`] or [`Shell::regen`] was rebuilt.
    pub fn scene_epoch(&self) -> u64 {
        self.scene_epoch
    }

    /// Regenerate if the document changed since the last regeneration, then rebuild the
    /// panels' view. Returns whether anything was rebuilt.
    pub fn sync(&mut self) -> bool {
        if self.regen.revision == self.document.revision() {
            return false;
        }
        self.regen = c360_model::regenerate(&self.document, &self.kernel);
        self.refresh_view();
        true
    }

    /// Rebuild the panels' view (after browser state changes) without regenerating.
    pub fn refresh_view(&mut self) {
        let active = self.design.active_sketch;
        self.design = DesignView::project(
            &self.document,
            &self.regen,
            &self.document_name,
            &self.node_states,
        );
        self.design.active_sketch = active.filter(|n| self.design.root.find(*n).is_some());
        // Forget picks of things that no longer exist (deleted, rolled back, cut away).
        let stale: Vec<_> = self
            .selection
            .selected()
            .iter()
            .copied()
            .filter(|e| !self.entity_exists(*e))
            .collect();
        for e in stale {
            self.selection.deselect(e);
        }
        self.scene_epoch += 1;
    }

    /// Whether a selected entity still refers to something in the design.
    fn entity_exists(&self, e: crate::selection::EntityRef) -> bool {
        if let Some((body, _)) = crate::design::topo_of(e) {
            return self.regen.body(body).is_some();
        }
        match crate::design::node_body(e.id) {
            Some(body) if e.kind == crate::selection::EntityKind::Body => {
                self.regen.body(body).is_some()
            }
            _ => self.design.root.find(e.id).is_some() || e.id < crate::design::node::FEATURE,
        }
    }

    /// Toggle a browser row's eye.
    pub fn toggle_visibility(&mut self, id: crate::design::NodeId) {
        if let Some(node) = self.design.root.find(id)
            && node.kind.has_visibility()
        {
            self.node_states.visible.insert(id, !node.visible);
            self.refresh_view();
        }
    }

    /// Run a document edit; on failure, show the error in the status bar.
    pub fn edit_document(
        &mut self,
        ctx: &egui::Context,
        f: impl FnOnce(&mut Document) -> Result<(), c360_model::ModelError>,
    ) {
        if let Err(e) = f(&mut self.document) {
            self.notify(ctx, e.to_string());
        }
        self.sync();
    }

    /// Apply loaded preferences: theme, UI scale, units, panels and recent commands.
    pub fn apply_preferences(&mut self, ctx: &egui::Context, prefs: &Preferences) {
        self.theme = prefs.theme;
        theme::set_choice(ctx, prefs.theme);
        ctx.set_zoom_factor(prefs.ui_scale);
        self.default_units = prefs.default_units;
        self.panels = prefs.panels.into();
        self.recent.clone_from(&prefs.recent_commands);
    }

    /// The current preferences.
    pub fn preferences(&self, ctx: &egui::Context) -> Preferences {
        Preferences {
            theme: self.theme,
            ui_scale: ctx.zoom_factor(),
            default_units: self.default_units,
            panels: self.panels.into(),
            recent_commands: self.recent.clone(),
        }
        .sanitized()
    }

    /// Set what the About dialog shows. A crash report from the previous run opens the
    /// crash notice.
    pub fn set_app_info(&mut self, info: crate::diagnostics::AppInfo) {
        self.about.crash_notice = info.previous_crash.is_some();
        self.about.info = info;
    }

    /// Build, log and crash report details shown in About.
    pub fn app_info(&self) -> &crate::diagnostics::AppInfo {
        &self.about.info
    }

    /// Remember `prefs` as the state on disk, so [`Shell::save_preferences`] skips them.
    pub fn mark_preferences_saved(&mut self, prefs: Preferences) {
        self.saved_prefs = Some(prefs);
    }

    /// Write preferences to the platform config directory if they changed.
    pub fn save_preferences(&mut self, ctx: &egui::Context) {
        let prefs = self.preferences(ctx);
        if self.saved_prefs.as_ref() == Some(&prefs) {
            return;
        }
        match prefs.save() {
            Ok(()) => self.saved_prefs = Some(prefs),
            Err(e) => log::warn!("could not save preferences: {e}"),
        }
    }

    /// The running command, if any.
    pub fn active_command(&self) -> Option<&dyn Command> {
        self.active.as_deref()
    }

    /// The tab the ribbon shows: the contextual Sketch tab while sketching.
    pub fn visible_tab(&self) -> RibbonTab {
        if self.design.active_sketch.is_some() {
            RibbonTab::Sketch
        } else {
            self.tab
        }
    }

    /// Post a status bar message.
    pub fn notify(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        let text = text.into();
        log::info!("{text}");
        self.message = Some(Message {
            text,
            time: ctx.input(|i| i.time),
        });
    }

    /// Run a command by spec: start its dialog or perform its action.
    pub fn run(&mut self, ctx: &egui::Context, spec: &'static CommandSpec) {
        if spec.id != "command_palette" {
            self.recent.retain(|r| r != spec.id);
            self.recent.insert(0, spec.id.to_owned());
            self.recent.truncate(Preferences::RECENT_LIMIT);
        }
        match command::instantiate(spec) {
            Ok(cmd) => self.start(ctx, cmd),
            Err(action) => self.run_action(ctx, action),
        }
    }

    /// Run a command by id. Unknown ids are logged and ignored.
    pub fn run_id(&mut self, ctx: &egui::Context, id: &str) {
        match command::registry::find(id) {
            Some(spec) => self.run(ctx, spec),
            None => log::warn!("unknown command `{id}`"),
        }
    }

    /// Start an interactive command, cancelling any running one.
    pub fn start(&mut self, ctx: &egui::Context, mut cmd: Box<dyn Command>) {
        self.cancel_active();
        let mut message = None;
        cmd.begin(&mut CommandContext {
            design: &self.design,
            document: &mut self.document,
            selection: &mut self.selection,
            message: &mut message,
        });
        self.sync();
        if let Some(m) = message {
            self.notify(ctx, m);
        }
        self.command_error = None;
        self.active = Some(cmd);
    }

    /// Commit the running command. On failure it keeps running with the error shown.
    pub fn commit_active(&mut self, ctx: &egui::Context) {
        let Some(mut cmd) = self.active.take() else {
            return;
        };
        let mut message = None;
        let result = cmd.commit(&mut CommandContext {
            design: &self.design,
            document: &mut self.document,
            selection: &mut self.selection,
            message: &mut message,
        });
        self.sync();
        match result {
            Ok(()) => {
                if let Some(m) = message {
                    self.notify(ctx, m);
                }
                self.command_error = None;
            }
            Err(e) => {
                self.command_error = Some(e.to_string());
                self.active = Some(cmd);
            }
        }
    }

    /// Cancel the running command, if any.
    pub fn cancel_active(&mut self) {
        if let Some(mut cmd) = self.active.take() {
            let mut message = None;
            cmd.cancel(&mut CommandContext {
                design: &self.design,
                document: &mut self.document,
                selection: &mut self.selection,
                message: &mut message,
            });
            self.sync();
        }
        self.command_error = None;
    }

    /// Perform an immediate action.
    pub fn run_action(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Undo => {
                self.cancel_active();
                let label = self.document.history().undo_label().map(str::to_owned);
                let text = match (self.document.undo(), label) {
                    (Ok(true), Some(label)) => format!("Undo {label}"),
                    (Ok(_), _) => "Nothing to undo".to_owned(),
                    (Err(e), _) => e.to_string(),
                };
                self.selection.clear();
                self.sync();
                self.notify(ctx, text);
            }
            Action::Redo => {
                self.cancel_active();
                let label = self.document.history().redo_label().map(str::to_owned);
                let text = match (self.document.redo(), label) {
                    (Ok(true), Some(label)) => format!("Redo {label}"),
                    (Ok(_), _) => "Nothing to redo".to_owned(),
                    (Err(e), _) => e.to_string(),
                };
                self.selection.clear();
                self.sync();
                self.notify(ctx, text);
            }
            Action::FinishSketch => {
                self.cancel_active();
                self.design.active_sketch = None;
                self.refresh_view();
                self.notify(ctx, "Sketch finished");
            }
            Action::Delete => self.delete_selection(ctx),
            Action::SelectionFilters => self.filter_menu_open = true,
            Action::FitView => self.request_view(ViewRequest::FitAll),
            Action::ComputeAll => {
                self.regen = c360_model::regenerate(&self.document, &self.kernel);
                self.refresh_view();
                let failed = self.regen.errors().count();
                let text = if failed == 0 {
                    "Timeline recomputed".to_owned()
                } else {
                    format!("Timeline recomputed; {failed} feature(s) failed")
                };
                self.notify(ctx, text);
            }
            Action::New => self.request_file(FileRequest::New),
            Action::Open => self.request_file(FileRequest::Open),
            Action::Save => self.request_file(FileRequest::Save),
            Action::SaveAs => self.request_file(FileRequest::SaveAs),
            Action::ToggleConstruction => {
                let text = if self.design.active_sketch.is_some() {
                    "Toggled construction on selected sketch geometry"
                } else {
                    "Normal/Construction needs an active sketch"
                };
                self.notify(ctx, text);
            }
            Action::CommandPalette => self.palette.open(),
            Action::Parameters => self.dialogs.parameters = true,
            Action::Preferences => self.dialogs.preferences = true,
            Action::Shortcuts => self.dialogs.shortcuts = true,
            Action::About => self.about.open = true,
            Action::NotAvailable => {
                self.notify(ctx, "Not available yet");
            }
        }
    }

    /// Open a timeline feature for editing.
    pub fn edit_feature(&mut self, ctx: &egui::Context, id: c360_model::FeatureId) {
        let name = self
            .document
            .feature(id)
            .map_or_else(String::new, |n| n.feature.name.clone());
        self.notify(ctx, format!("Editing {name} is not available yet"));
    }

    /// Ask the viewport to move the camera. The latest request wins.
    pub fn request_view(&mut self, request: ViewRequest) {
        self.pending_view = Some(request);
    }

    /// Take the pending File menu request; called by the app each frame.
    pub fn take_file_request(&mut self) -> Option<FileRequest> {
        self.file_request.take()
    }

    /// Ask the app to carry out a File menu request on the next frame.
    pub fn request_file(&mut self, request: FileRequest) {
        self.cancel_active();
        self.file_request = Some(request);
    }

    /// Take the pending camera request; called by the viewport each frame.
    pub fn take_view_request(&mut self) -> Option<ViewRequest> {
        self.pending_view.take()
    }

    fn delete_selection(&mut self, ctx: &egui::Context) {
        if self.active.is_some() {
            self.notify(ctx, "Finish or cancel the current command before deleting");
            return;
        }
        let targets: Vec<_> = self.selection.selected().to_vec();
        if targets.is_empty() {
            self.notify(ctx, "Select something to delete");
            return;
        }
        // Sketches and construction features delete their timeline feature.
        let features: Vec<_> = targets
            .iter()
            .filter_map(|e| crate::design::node_feature(e.id))
            .filter(|f| self.document.feature(*f).is_some())
            .collect();
        let skipped = targets.len() - features.len();
        let result = self.document.transaction("Delete", |doc| {
            features.iter().try_for_each(|f| doc.delete_feature(*f))
        });
        self.selection.clear();
        self.sync();
        let text = match result {
            Err(e) => e.to_string(),
            Ok(()) if skipped == 0 => format!("Deleted {} item(s)", features.len()),
            Ok(()) => format!(
                "Deleted {} item(s); {skipped} can only be removed by deleting their feature in the timeline",
                features.len()
            ),
        };
        self.notify(ctx, text);
    }

    /// Draw all panels that take space from the viewport. Call before the central panel.
    pub fn show_panels(&mut self, ui: &mut egui::Ui) {
        self.handle_dialog_keys(ui.ctx());
        self.handle_shortcuts(ui.ctx());
        app_bar::show(self, ui);
        toolbar::show(self, ui);
        status_bar::show(self, ui);
        if self.panels.timeline {
            timeline::show(self, ui);
        }
        if self.panels.data {
            side_panels::data_panel(self, ui);
        }
        if self.panels.browser {
            browser::show(self, ui);
        }
        if self.panels.comments {
            side_panels::comments_panel(self, ui);
        }
    }

    /// Draw overlays on top of the viewport area `viewport`. Call after the central panel.
    pub fn show_overlays(&mut self, ctx: &egui::Context, viewport: egui::Rect) {
        if !self.panels.browser {
            side_panels::collapsed_tab(self, ctx, viewport, side_panels::Side::Browser);
        }
        if !self.panels.comments {
            side_panels::collapsed_tab(self, ctx, viewport, side_panels::Side::Comments);
        }
        navbar::show(self, ctx, viewport);
        command_dialog::show(self, ctx, viewport);
        if self.filter_menu_open {
            toolbar::selection_filter_window(self, ctx, viewport);
        }
        dialogs::show(self, ctx, viewport);
        about::show(self, ctx, viewport);
        palette::show(self, ctx, viewport);
        self.typing = ctx.text_edit_focused();
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.palette.open {
            return;
        }
        for id in self.keymap.take_pressed(ctx) {
            self.run_id(ctx, id);
        }
    }

    fn handle_dialog_keys(&mut self, ctx: &egui::Context) {
        if self.active.is_none() || self.palette.open {
            return;
        }
        // Esc and Enter in a text field are the field's: leave the field, or commit it.
        let typing = self.typing || ctx.text_edit_focused();
        if !typing && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.cancel_active();
        } else if !typing
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        {
            self.commit_active(ctx);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::selection::{EntityKind, EntityRef, PickMode};

    /// A document with a rectangle sketch on the ground plane.
    pub(crate) fn sketch_document() -> Document {
        let mut doc = Document::new();
        let mut data = c360_model::sketch::SketchData::new(c360_model::PlaneRef::Origin {
            component: doc.root_component(),
            plane: c360_model::naming::OriginPlane::XZ,
        });
        data.add_rectangle([0.0, 0.0], [40.0, 20.0]);
        doc.add_feature(c360_model::Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: c360_model::FeatureKind::Sketch(data),
        })
        .unwrap();
        doc
    }

    #[test]
    fn document_edits_are_undoable_and_reproject() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(sketch_document(), "Test");
        assert_eq!(shell.design.timeline.len(), 1);
        let sketch = shell.design.timeline[0].id;
        shell.edit_document(&ctx, |d| d.rename_feature(sketch, "Base"));
        assert_eq!(shell.design.timeline[0].name, "Base");
        shell.run_action(&ctx, Action::Undo);
        assert_eq!(shell.design.timeline[0].name, "Sketch1");
        shell.run_action(&ctx, Action::Redo);
        assert_eq!(shell.design.timeline[0].name, "Base");
        assert_eq!(shell.regen.sketches[&sketch].regions.len(), 1);
    }

    #[test]
    fn failed_commit_keeps_command_open() {
        let ctx = egui::Context::default();
        let mut shell = Shell::default();
        shell.run_id(&ctx, "fillet");
        shell.commit_active(&ctx);
        assert!(shell.active_command().is_some());
        assert!(shell.command_error.as_deref().unwrap().contains("Edges"));
        shell.cancel_active();
        assert!(shell.active_command().is_none());
        assert_eq!(
            shell.selection.filter(),
            crate::selection::SelectionFilter::ALL
        );
    }

    #[test]
    fn sketch_mode_switches_ribbon() {
        let mut shell = Shell::new(sketch_document(), "Test");
        assert_eq!(shell.visible_tab(), RibbonTab::Solid);
        shell.design.active_sketch = shell.design.timeline[0].node;
        assert_eq!(shell.visible_tab(), RibbonTab::Sketch);
    }

    #[test]
    fn delete_removes_a_selected_sketch() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(sketch_document(), "Test");
        let node = shell.design.timeline[0].node.unwrap();
        shell
            .selection
            .pick(EntityRef::new(EntityKind::Sketch, node), PickMode::Replace);
        shell.run_id(&ctx, "delete");
        assert!(shell.design.root.find(node).is_none());
        assert!(shell.design.timeline.is_empty());
        shell.run_action(&ctx, Action::Undo);
        assert!(shell.design.root.find(node).is_some());
    }

    #[test]
    fn replacing_the_document_resets_state() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(sketch_document(), "Old");
        shell.run_id(&ctx, "fillet");
        shell.replace_document(Document::new(), "New");
        assert!(shell.active_command().is_none());
        assert!(shell.design.timeline.is_empty());
        assert_eq!(shell.design.name, "New");
    }

    /// Draw the whole shell for a few frames without a GPU.
    pub(crate) fn render_headless(shell: &mut Shell, ctx: &egui::Context, frames: usize) {
        for _ in 0..frames {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                shell.show_panels(ui);
                let viewport = egui::CentralPanel::default().show(ui, |_| {}).response.rect;
                shell.show_overlays(ui.ctx(), viewport);
            });
            // No renderer consumes the font atlas here.
            output.textures_delta.clear();
        }
    }

    fn key_press(key: egui::Key) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        }
    }

    fn run_frame(shell: &mut Shell, ctx: &egui::Context, input: egui::RawInput) {
        let mut output = ctx.run_ui(input, |ui| {
            shell.show_panels(ui);
            let viewport = egui::CentralPanel::default().show(ui, |_| {}).response.rect;
            shell.show_overlays(ui.ctx(), viewport);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn shortcuts_start_commands_and_open_the_palette() {
        let ctx = egui::Context::default();
        let mut shell = Shell::default();
        run_frame(&mut shell, &ctx, key_press(egui::Key::E));
        assert_eq!(shell.active_command().unwrap().spec().id, "extrude");
        assert_eq!(shell.recent, ["extrude"]);
        run_frame(&mut shell, &ctx, key_press(egui::Key::Escape));
        assert!(shell.active_command().is_none());
        run_frame(&mut shell, &ctx, key_press(egui::Key::S));
        assert!(shell.palette.open);
        // While the palette is open, letters are search text, not shortcuts.
        run_frame(&mut shell, &ctx, key_press(egui::Key::F));
        assert!(shell.active_command().is_none());
        assert_eq!(
            shell.recent,
            ["extrude"],
            "opening the palette is not recent"
        );
    }

    #[test]
    fn preferences_round_trip_through_the_shell() {
        let ctx = egui::Context::default();
        let mut shell = Shell::default();
        let prefs = Preferences {
            theme: ThemeChoice::Dark,
            ui_scale: 1.5,
            default_units: LengthUnit::In,
            panels: PanelPrefs {
                comments: true,
                ..Default::default()
            },
            recent_commands: vec!["hole".into()],
        };
        shell.apply_preferences(&ctx, &prefs);
        // Zoom changes take effect on the next frame.
        run_frame(&mut shell, &ctx, egui::RawInput::default());
        assert_eq!(shell.theme, ThemeChoice::Dark);
        assert!(shell.panels.comments);
        assert_eq!(ctx.zoom_factor(), 1.5);
        assert_eq!(shell.preferences(&ctx), prefs);
    }

    #[test]
    fn actions_open_dialogs_and_palette() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx, ThemeChoice::Light);
        let mut shell = Shell::default();
        for id in ["parameters", "preferences", "shortcuts"] {
            shell.run_id(&ctx, id);
        }
        assert!(shell.dialogs.parameters && shell.dialogs.preferences && shell.dialogs.shortcuts);
        shell.run_action(&ctx, Action::CommandPalette);
        assert!(shell.palette.open);
        render_headless(&mut shell, &ctx, 3);
        assert!(shell.palette.open, "palette stays open while focused");
    }

    #[test]
    fn renders_headless_in_both_themes() {
        for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx, choice);
            let mut shell = Shell::new(sketch_document(), "Test");
            shell.panels.data = true;
            shell.panels.comments = true;
            shell.filter_menu_open = true;
            shell.run_id(&ctx, "extrude");
            render_headless(&mut shell, &ctx, 3);
            assert!(shell.active_command().is_some(), "dialog survives drawing");
            shell.panels.browser = false;
            shell.panels.comments = false;
            shell.design.active_sketch = shell.design.timeline[0].node;
            render_headless(&mut shell, &ctx, 2);
        }
    }
}
