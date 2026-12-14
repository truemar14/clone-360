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
mod bom;
mod browser;
mod command_dialog;
mod dialogs;
mod exchange;
mod links;
pub mod motion;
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
use crate::file::{DxfRequest, FileRequest};
use crate::prefs::{PanelPrefs, Preferences};
use crate::selection::Selection;
use crate::sketch::plane::PlanePick;
use crate::sketch::{MarkerRestore, SketchContext, SketchSession, Tool, View};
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
    /// Minutes between autosaves; 0 is off.
    pub autosave_minutes: u32,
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
    /// A DXF file to ask for (Insert DXF, Save As DXF); the app takes it with
    /// [`Shell::take_dxf_request`].
    dxf_request: Option<DxfRequest>,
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
    /// The sketch being edited, if any.
    pub sketch: Option<SketchSession>,
    /// Create Sketch waiting for a plane.
    plane_pick: Option<PlanePick>,
    /// A sketch tool to start once the plane is picked.
    pending_tool: Option<Tool>,
    about: about::AboutState,
    exchange: exchange::ExchangeState,
    /// The section view kept after Section Analysis, until removed.
    section: Option<command::SectionDef>,
    /// A component drag or joint animation in progress.
    motion: Option<motion::Motion>,
    bom: bom::BomState,
    links: links::LinkState,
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
            autosave_minutes: crate::recovery::DEFAULT_MINUTES,
            keymap: Keymap::default(),
            recent: Vec::new(),
            saved_prefs: None,
            unsaved: false,
            file_request: None,
            dxf_request: None,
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
            sketch: None,
            plane_pick: None,
            pending_tool: None,
            about: about::AboutState::default(),
            exchange: exchange::ExchangeState::default(),
            section: None,
            motion: None,
            bom: bom::BomState::default(),
            links: links::LinkState::default(),
        }
    }

    /// Replace the document (File › New or Open): drops the running command, selection
    /// and browser state, and regenerates.
    pub fn replace_document(&mut self, document: Document, name: &str) {
        self.cancel_active();
        self.reset_exchange();
        self.section = None;
        self.motion = None;
        self.links = links::LinkState::default();
        self.selection.clear();
        self.sketch = None;
        self.plane_pick = None;
        self.pending_tool = None;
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
        if let Some(s) = &mut self.sketch {
            s.document_changed(self.document.revision());
        }
        self.refresh_view();
        true
    }

    /// Rebuild the panels' view (after browser state changes) without regenerating.
    pub fn refresh_view(&mut self) {
        self.design = DesignView::project(
            &self.document,
            &self.regen,
            &self.document_name,
            &self.node_states,
        );
        self.mark_links();
        // Leave sketch mode if the sketch went away (undo, delete, another file).
        if let Some(s) = &self.sketch
            && !matches!(
                self.document.feature(s.feature).map(|n| &n.feature.kind),
                Some(c360_model::FeatureKind::Sketch(_))
            )
        {
            self.sketch = None;
        }
        self.design.active_sketch = self
            .sketch
            .as_ref()
            .map(|s| crate::design::feature_node(s.feature));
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
        if e.kind == crate::selection::EntityKind::Feature {
            return crate::design::node_feature(e.id)
                .is_some_and(|f| self.document.feature(f).is_some());
        }
        if let Some((sketch, region)) = crate::design::profile_of(e) {
            return self
                .regen
                .sketches
                .get(&sketch)
                .is_some_and(|g| region < g.regions.len());
        }
        if let Some((sketch, entity)) = crate::design::sketch_entity_of(e) {
            return self
                .regen
                .sketches
                .get(&sketch)
                .is_some_and(|g| g.entities.contains_key(&entity));
        }
        if let Some((body, _)) = crate::design::topo_of(e) {
            return self.regen.body(body).is_some();
        }
        match crate::design::node_body(e.id) {
            Some(body) if e.kind == crate::selection::EntityKind::Body => {
                self.regen.body(body).is_some() || self.regen.mesh(body).is_some()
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

    /// Activate the component of a browser row (the root row activates the root).
    pub fn activate_component_row(&mut self, ctx: &egui::Context, id: crate::design::NodeId) {
        let component = match crate::design::node_occurrence(id) {
            Some(occ) => self.document.occurrence(occ).map(|o| o.component),
            None if id == crate::design::node::ROOT => Some(self.document.root_component()),
            None => None,
        };
        let Some(component) = component else { return };
        if let Err(e) = self.document.set_active_component(component) {
            self.notify(ctx, crate::design::sentence(&e.to_string()));
        }
        self.refresh_view();
    }

    /// Run a document edit; on failure, show the error in the status bar.
    pub fn edit_document(
        &mut self,
        ctx: &egui::Context,
        f: impl FnOnce(&mut Document) -> Result<(), c360_model::ModelError>,
    ) {
        // A running command may hold an open history group (a live preview); an edit
        // from elsewhere must not land inside it, so the command ends first.
        self.cancel_active();
        if let Err(e) = f(&mut self.document) {
            self.notify(ctx, crate::design::sentence(&e.to_string()));
        }
        self.sync();
    }

    /// Apply loaded preferences: theme, UI scale, units, panels and recent commands.
    pub fn apply_preferences(&mut self, ctx: &egui::Context, prefs: &Preferences) {
        self.theme = prefs.theme;
        theme::set_choice(ctx, prefs.theme);
        ctx.set_zoom_factor(prefs.ui_scale);
        self.default_units = prefs.default_units;
        self.autosave_minutes = prefs.autosave_minutes;
        self.panels = prefs.panels.into();
        self.recent.clone_from(&prefs.recent_commands);
    }

    /// The current preferences.
    pub fn preferences(&self, ctx: &egui::Context) -> Preferences {
        Preferences {
            theme: self.theme,
            ui_scale: ctx.zoom_factor(),
            default_units: self.default_units,
            autosave_minutes: self.autosave_minutes,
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
        if spec.id == "create_sketch" {
            self.create_sketch(ctx, None);
            return;
        }
        if let Some(tool) = Tool::for_command(spec.id) {
            self.cancel_active();
            match &mut self.sketch {
                // The status bar shows the tool's prompt.
                Some(s) => s.set_tool(tool),
                // Fusion asks for a plane first, then starts the tool.
                None => self.create_sketch(ctx, Some(tool)),
            }
            return;
        }
        match command::instantiate(spec) {
            Ok(cmd) => self.start(ctx, cmd),
            Err(action) => self.run_action(ctx, action),
        }
    }

    /// Create Sketch: on a plane picked in the browser, or ask for one in the viewport.
    fn create_sketch(&mut self, ctx: &egui::Context, tool: Option<Tool>) {
        self.cancel_active();
        self.finish_sketch();
        self.pending_tool = tool;
        if let Some(plane) = self.selected_plane() {
            self.selection.clear();
            self.start_sketch(ctx, plane);
            return;
        }
        // The same size the scene draws planes at, so the squares match.
        let extent = crate::scene_sync::display_size(&self.regen);
        let construction = self
            .regen
            .planes
            .iter()
            .filter(|(f, _)| self.design.is_visible(crate::design::feature_node(**f)))
            .map(|(f, p)| (*f, *p))
            .collect();
        self.plane_pick = Some(
            PlanePick::new(extent, self.document.active_component())
                .with_construction(construction),
        );
        // A leftover message would hide the "select a plane" prompt.
        self.message = None;
    }

    /// A selected origin or construction plane, or planar body face, if any.
    fn selected_plane(&self) -> Option<c360_model::PlaneRef> {
        use crate::selection::EntityKind as K;
        self.selection
            .selected()
            .iter()
            .filter(|e| matches!(e.kind, K::Construction | K::Face))
            .find_map(|e| self.sketch_plane(*e).map(|(plane, _)| plane))
    }

    /// The plane a sketch on `e` would lie on, with its frame: an origin or construction
    /// plane, or a planar body face.
    fn sketch_plane(
        &self,
        e: crate::selection::EntityRef,
    ) -> Option<(c360_model::PlaneRef, c360_core_math::Frame3)> {
        let plane = command::plane_ref(e, &self.document, &self.regen).ok()?;
        let frame = crate::inspect::plane_frame(&plane, &self.regen)?;
        Some((plane, frame))
    }

    /// Add a sketch on `plane` and open it.
    fn start_sketch(&mut self, ctx: &egui::Context, plane: c360_model::PlaneRef) {
        self.cancel_active();
        self.plane_pick = None;
        let component = self.document.active_component();
        let result = self.document.add_feature(c360_model::Feature {
            name: String::new(),
            component,
            kind: c360_model::FeatureKind::Sketch(c360_model::sketch::SketchData::new(plane)),
        });
        self.sync();
        match result {
            Ok(id) => self.open_sketch(id, None),
            Err(e) => self.notify(ctx, e.to_string()),
        }
    }

    /// Enter sketch mode on sketch `id` and look straight at it.
    fn open_sketch(&mut self, id: c360_model::FeatureId, restore: Option<MarkerRestore>) {
        let mut session = SketchSession::new(id);
        session.restore_marker = restore;
        session.document_changed(self.document.revision());
        if let Some(tool) = self.pending_tool.take() {
            session.set_tool(tool);
        }
        self.sketch = Some(session);
        self.refresh_view();
        self.request_view(ViewRequest::LookAtSketch(id));
        // A leftover message would hide the tool's prompt.
        self.message = None;
    }

    /// Leave sketch mode, rolling the timeline forward again if it was rolled back to
    /// edit the sketch.
    fn finish_sketch(&mut self) {
        let Some(session) = self.sketch.take() else {
            return;
        };
        let marker = match session.restore_marker {
            Some(MarkerRestore::Start) => Some(0),
            Some(MarkerRestore::After(f)) => self
                .document
                .timeline()
                .iter()
                .position(|x| *x == f)
                .map(|i| i + 1),
            None => None,
        };
        if let Some(marker) = marker {
            let _ = self.document.set_marker(marker);
        }
        self.sync();
        self.refresh_view();
    }

    /// Status bar prompt from sketch mode, if it has one.
    pub fn sketch_hint(&self) -> Option<String> {
        if self.plane_pick.is_some() {
            return Some("Create Sketch: select a plane (Esc cancels)".into());
        }
        self.sketch.as_ref().map(SketchSession::hint)
    }

    /// How constrained the open sketch is, e.g. "4 DOF" or "Fully constrained".
    pub fn sketch_freedom(&self) -> Option<String> {
        let session = self.sketch.as_ref()?;
        let report = &self.regen.sketches.get(&session.feature)?.report;
        Some(match (report.status, report.dof) {
            (c360_sketch::SolveStatus::Solved, Some(0)) => "Fully constrained".into(),
            (c360_sketch::SolveStatus::Solved, Some(n)) => format!("{n} DOF"),
            (c360_sketch::SolveStatus::Solved, None) => return None,
            _ => "Not solved".into(),
        })
    }

    /// The command id of the active sketch tool, for highlighting its button.
    pub fn sketch_tool_command(&self) -> Option<&'static str> {
        self.sketch.as_ref().and_then(|s| s.tool.command_id())
    }

    /// Whether viewport clicks belong to sketch mode (drawing or picking a plane).
    pub fn sketch_owns_viewport(&self) -> bool {
        self.sketch.is_some() || self.plane_pick.is_some()
    }

    /// One frame of sketch mode in the viewport: pick a plane, or run the active tool
    /// and draw the sketch.
    ///
    /// `clicked_body` is the body face or edge under this frame's click, if any: Create
    /// Sketch accepts a planar face, and Project takes either.
    pub fn sketch_frame(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        clicked: bool,
        view: &View<'_>,
        clicked_body: Option<crate::selection::EntityRef>,
    ) {
        let ctx = ui.ctx().clone();
        let face = clicked_body
            .filter(|e| e.kind == crate::selection::EntityKind::Face)
            .filter(|_| self.plane_pick.is_some())
            .and_then(|e| self.sketch_plane(e));
        if let Some(pick) = &mut self.plane_pick {
            if let Some(plane) = pick.frame(ui, response, clicked, view, face) {
                self.start_sketch(&ctx, plane);
            } else if let Some(plane) = self.selected_plane() {
                self.selection.clear();
                self.start_sketch(&ctx, plane);
            }
            return;
        }
        let Some(mut session) = self.sketch.take() else {
            return;
        };
        let mut message = None;
        let mut cx = SketchContext {
            document: &mut self.document,
            regen: &self.regen,
            message: &mut message,
        };
        let project = clicked_body.filter(|_| clicked && session.tool == Tool::Project);
        if let Some(e) = project {
            session.project(e, &mut cx);
        }
        session.frame(ui, response, clicked && project.is_none(), view, &mut cx);
        self.sketch = Some(session);
        self.sync();
        if let Some(m) = message {
            self.notify(&ctx, m);
        }
    }

    /// Run `f` on the open sketch with access to the document, then regenerate.
    fn with_sketch<T>(
        &mut self,
        ctx: &egui::Context,
        f: impl FnOnce(&mut SketchSession, &mut SketchContext<'_>) -> T,
    ) -> Option<T> {
        let mut session = self.sketch.take()?;
        let mut message = None;
        let out = f(
            &mut session,
            &mut SketchContext {
                document: &mut self.document,
                regen: &self.regen,
                message: &mut message,
            },
        );
        self.sketch = Some(session);
        self.sync();
        if let Some(m) = message {
            self.notify(ctx, m);
        }
        Some(out)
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
        // Playback holds a history group of its own; stop it before the command opens one.
        timeline::stop_playback(self);
        // A modeling command ends sketch mode, as in Fusion. Sketch-only commands (not
        // built yet: they report "not available") leave it open.
        if !matches!(cmd.spec().behavior, command::Behavior::Sketch { .. }) {
            self.finish_sketch();
        }
        self.plane_pick = None;
        self.pending_tool = None;
        let mut message = None;
        cmd.begin(&mut CommandContext {
            regen: &self.regen,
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
        // Validate against the latest preview the command made.
        self.sync();
        let mut message = None;
        let result = cmd.commit(&mut CommandContext {
            regen: &self.regen,
            design: &self.design,
            document: &mut self.document,
            selection: &mut self.selection,
            message: &mut message,
        });
        self.sync();
        match result {
            Ok(()) => {
                if let Some(section) = cmd.section(&self.regen) {
                    self.section = Some(section);
                }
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

    /// The cut to show in the viewport: the running command's, else the kept one.
    pub fn section_plane(&self) -> Option<c360_render::SectionPlane> {
        let running = self.active.as_ref().and_then(|c| c.section(&self.regen));
        running
            .or_else(|| self.section.clone())?
            .resolve(&self.regen)
    }

    /// Whether a Section Analysis is kept on and still cuts: a section on a face that an
    /// edit removed cuts nothing until the face comes back.
    pub fn has_section(&self) -> bool {
        self.section
            .as_ref()
            .is_some_and(|s| s.resolve(&self.regen).is_some())
    }

    /// Remove the kept Section Analysis.
    pub fn clear_section(&mut self) {
        self.section = None;
    }

    /// Cancel the running command, if any.
    pub fn cancel_active(&mut self) {
        if let Some(mut cmd) = self.active.take() {
            let mut message = None;
            cmd.cancel(&mut CommandContext {
                regen: &self.regen,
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
            Action::InsertDxf | Action::SaveSketchDxf => {
                self.cancel_active();
                if self.sketch.is_none() {
                    self.notify(
                        ctx,
                        "Open a sketch first: create one or edit one from the browser",
                    );
                    return;
                }
                if let Some(s) = &mut self.sketch {
                    s.set_tool(Tool::Select);
                }
                self.dxf_request = Some(if action == Action::InsertDxf {
                    DxfRequest::Insert
                } else {
                    DxfRequest::Save {
                        file_name: format!("{}.dxf", self.open_sketch_name()),
                    }
                });
            }
            Action::FinishSketch => {
                self.cancel_active();
                self.plane_pick = None;
                self.pending_tool = None;
                if self.sketch.is_some() {
                    self.finish_sketch();
                    self.notify(ctx, "Sketch finished");
                }
            }
            Action::Delete => {
                if self.active.is_none()
                    && self.with_sketch(ctx, |s, cx| s.delete_selected(cx)) == Some(true)
                {
                    return;
                }
                self.delete_selection(ctx);
            }
            Action::AnimateJoint => {
                self.cancel_active();
                let joint = self.selection.selected().iter().find_map(|e| {
                    match crate::command::joints::joint_feature(*e, &self.document) {
                        Some((id, c360_model::FeatureKind::Joint(_))) => Some(id),
                        _ => None,
                    }
                });
                let Some(id) = joint else {
                    self.notify(ctx, "Select a joint in the browser first");
                    return;
                };
                if let Err(e) = self.animate_joint(id) {
                    self.notify(ctx, crate::design::sentence(&e));
                }
            }
            Action::SelectionFilters => self.filter_menu_open = true,
            Action::Select => {
                self.cancel_active();
                if let Some(s) = &mut self.sketch {
                    s.set_tool(Tool::Select);
                }
                let text = if self.sketch_owns_viewport() {
                    "Click to select sketch geometry"
                } else {
                    "Click to select; drag left to right to select what is inside the window, right to left to select what it touches"
                };
                self.notify(ctx, text);
            }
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
            Action::Export => self.open_export(ctx, false),
            Action::Print3d => self.open_export(ctx, true),
            Action::InsertMesh => self.request_insert_mesh(),
            Action::ImportStep => self.request_import_step(),
            Action::ToggleConstruction => {
                match self.with_sketch(ctx, |s, cx| s.toggle_construction(cx)) {
                    Some(true) => {}
                    Some(false) => self.notify(ctx, "Select sketch curves to toggle construction"),
                    None => self.notify(ctx, "Normal/Construction needs an active sketch"),
                }
            }
            Action::CommandPalette => self.palette.open(),
            Action::Parameters => self.dialogs.parameters = true,
            Action::Preferences => self.dialogs.preferences = true,
            Action::Shortcuts => self.dialogs.shortcuts = true,
            Action::BillOfMaterials => self.open_bom(),
            Action::InsertDesign => self.request_insert_design(),
            Action::UpdateLinks => self.update_links(ctx, None),
            Action::About => self.about.open = true,
            Action::NotAvailable => {
                self.notify(ctx, "Not available yet");
            }
        }
    }

    /// Open a timeline feature for editing.
    pub fn edit_feature(&mut self, ctx: &egui::Context, id: c360_model::FeatureId) {
        if matches!(
            self.document.feature(id).map(|n| &n.feature.kind),
            Some(c360_model::FeatureKind::Sketch(_))
        ) {
            self.cancel_active();
            self.finish_sketch();
            self.plane_pick = None;
            // Roll back to just after the sketch so later features do not hide it, and
            // roll forward again on Finish Sketch.
            let index = self.document.timeline().iter().position(|f| *f == id);
            let marker = self.document.marker();
            let restore = match index {
                Some(i) if marker != i + 1 => {
                    let restore = match marker {
                        0 => MarkerRestore::Start,
                        m => MarkerRestore::After(self.document.timeline()[m - 1]),
                    };
                    let _ = self.document.set_marker(i + 1);
                    self.sync();
                    Some(restore)
                }
                _ => None,
            };
            self.open_sketch(id, restore);
            return;
        }
        // End the running command first: its preview may be the very feature, or change it.
        self.cancel_active();
        self.finish_sketch();
        if let Some(cmd) = command::edit_command(id, &self.document, &self.regen) {
            self.start(ctx, cmd);
            return;
        }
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

    /// Take the pending DXF file request; called by the app each frame.
    pub fn take_dxf_request(&mut self) -> Option<DxfRequest> {
        self.dxf_request.take()
    }

    /// The open sketch's name, for file names.
    fn open_sketch_name(&self) -> String {
        self.sketch
            .as_ref()
            .and_then(|s| self.document.feature(s.feature))
            .map(|f| f.feature.name.trim().to_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Sketch".to_owned())
    }

    /// Insert DXF: read `path` and add its curves to the open sketch.
    pub fn insert_dxf(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        let read = std::fs::File::open(path)
            .map_err(|e| e.to_string())
            .and_then(|f| {
                c360_io::dxf::read_dxf(
                    std::io::BufReader::new(f),
                    &c360_io::ImportOptions::default(),
                )
                .map_err(|e| e.to_string())
            });
        let file = match read {
            Ok(file) => file,
            Err(e) => {
                self.notify(ctx, format!("Could not read {}: {e}", path.display()));
                return;
            }
        };
        if let Some(Some(text)) = self.with_sketch(ctx, |s, cx| s.insert_drawings(cx, &file)) {
            self.notify(ctx, text);
        }
    }

    /// Save As DXF: write the open sketch to `path` in the document's length unit.
    pub fn save_sketch_dxf(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        let Some(session) = &self.sketch else {
            return;
        };
        let unit = io_unit(self.document.settings().length_unit);
        let written = std::fs::File::create(path)
            .map_err(|e| e.to_string())
            .and_then(|f| {
                let mut sink = std::io::BufWriter::new(f);
                session.write_dxf(&self.regen, &mut sink, unit)?;
                std::io::Write::flush(&mut sink).map_err(|e| e.to_string())
            });
        let text = match written {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("Could not save {}: {e}", path.display()),
        };
        self.notify(ctx, text);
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
        // Sketches, construction features and joints delete their timeline feature.
        let features: Vec<_> = targets
            .iter()
            .filter(|e| {
                use crate::selection::EntityKind as K;
                matches!(e.kind, K::Sketch | K::Construction | K::Joint)
            })
            .filter_map(|e| crate::design::node_feature(e.id))
            .filter(|f| self.document.feature(*f).is_some())
            .collect();
        // Components delete their occurrence (and an unused component definition).
        let occurrences: Vec<_> = targets
            .iter()
            .filter_map(|e| crate::design::component_occurrence(*e))
            .collect();
        let skipped = targets.len() - features.len() - occurrences.len();
        let result = self.document.transaction("Delete", |doc| {
            features.iter().try_for_each(|f| doc.delete_feature(*f))?;
            occurrences.iter().try_for_each(|o| {
                // A parent deleted first takes its children with it.
                if doc.occurrence(*o).is_some() {
                    doc.delete_occurrence(*o)
                } else {
                    Ok(())
                }
            })
        });
        self.selection.clear();
        self.sync();
        let text = match result {
            Err(e) => e.to_string(),
            Ok(()) if skipped == 0 => {
                format!("Deleted {} item(s)", features.len() + occurrences.len())
            }
            Ok(()) => format!(
                "Deleted {} item(s); {skipped} can only be removed by deleting their feature in the timeline",
                features.len() + occurrences.len()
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
        exchange::show(self, ctx, viewport);
        bom::show(self, ctx, viewport);
        about::show(self, ctx, viewport);
        palette::show(self, ctx, viewport);
        self.typing = ctx.text_edit_focused();
    }

    /// Esc steps out of the sketch tool (then the selection); Enter ends a spline or line
    /// chain. Keys typed into a field are the field's.
    fn handle_sketch_keys(&mut self, ctx: &egui::Context) {
        let typing = self.typing
            || ctx.text_edit_focused()
            || self.sketch.as_ref().is_some_and(SketchSession::is_typing);
        if typing {
            return;
        }
        if self.plane_pick.is_some() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.plane_pick = None;
                self.pending_tool = None;
            }
            return;
        }
        let Some(session) = &mut self.sketch else {
            return;
        };
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && session.escape() {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
            self.with_sketch(ctx, |s, cx| s.enter(cx));
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Shortcuts are letters; while a dimension value is typed they are text.
        if self.sketch.as_ref().is_some_and(SketchSession::is_typing) {
            return;
        }
        if self.palette.open {
            return;
        }
        for id in self.keymap.take_pressed(ctx) {
            self.run_id(ctx, id);
        }
    }

    fn handle_dialog_keys(&mut self, ctx: &egui::Context) {
        if self.active.is_none() && !self.palette.open {
            if self.motion.is_some()
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.stop_motion();
            }
            self.handle_sketch_keys(ctx);
        }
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

/// The exchange-format unit for a document length unit (millimetres for anything else).
fn io_unit(unit: c360_model::units::Unit) -> c360_io::LengthUnit {
    use c360_io::LengthUnit as L;
    use c360_model::units::Unit as U;
    match unit {
        U::Centimeter => L::Centimeter,
        U::Meter => L::Meter,
        U::Inch => L::Inch,
        U::Foot => L::Foot,
        _ => L::Millimeter,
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

    /// Two components: a grounded 40 × 40 × 10 base at the origin and a 10 × 10 × 20
    /// post off to the side at (100, 3, 7), each a block standing on its ground plane.
    pub(crate) fn two_component_document() -> Document {
        use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
        use c360_model::naming::OriginPlane;
        use c360_model::sketch::SketchData;
        let mut doc = Document::new();
        let root = doc.root_component();
        let block = |doc: &mut Document, name: &str, w: f64, h: &str| {
            let (component, occ) = doc.add_component(root, name).unwrap();
            let mut data = SketchData::new(c360_model::PlaneRef::Origin {
                component,
                plane: OriginPlane::XZ,
            });
            data.add_rectangle([0.0, 0.0], [w, w]);
            let sketch = doc
                .add_feature(c360_model::Feature {
                    name: String::new(),
                    component,
                    kind: c360_model::FeatureKind::Sketch(data),
                })
                .unwrap();
            let regen = c360_model::regenerate(doc, &RustKernel);
            let profile = regen.sketches[&sketch].regions[0].reference.clone();
            let distance = doc.length(h).unwrap();
            doc.add_feature(c360_model::Feature {
                name: String::new(),
                component,
                kind: c360_model::FeatureKind::Extrude(ExtrudeFeature {
                    profiles: vec![profile],
                    start: ExtrudeStart::Profile,
                    extent: ExtrudeExtent::Distance { distance },
                    flip: false,
                    taper: None,
                    operation: BodyOperation::NewBody,
                    targets: Vec::new(),
                }),
            })
            .unwrap();
            occ
        };
        let base = block(&mut doc, "Base", 40.0, "10 mm");
        let post = block(&mut doc, "Post", 10.0, "20 mm");
        doc.set_occurrence_grounded(base, true).unwrap();
        doc.set_occurrence_placement(
            post,
            c360_model::Placement::from_isometry(&c360_core_math::Rigid3::translation(
                100.0, 3.0, 7.0,
            )),
        )
        .unwrap();
        doc
    }

    /// [`sketch_document`] with its 40 × 20 mm rectangle extruded 10 mm into a body.
    pub(crate) fn box_document() -> Document {
        use c360_model::feature::{BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart};
        let mut doc = sketch_document();
        let sketch = doc.timeline()[0];
        let regen = c360_model::regenerate(&doc, &RustKernel);
        let profile = regen.sketches[&sketch].regions[0].reference.clone();
        let distance = doc.length("10 mm").unwrap();
        doc.add_feature(c360_model::Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: c360_model::FeatureKind::Extrude(ExtrudeFeature {
                profiles: vec![profile],
                start: ExtrudeStart::Profile,
                extent: ExtrudeExtent::Distance { distance },
                flip: false,
                taper: None,
                operation: BodyOperation::NewBody,
                targets: Vec::new(),
            }),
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
    fn create_sketch_on_a_selected_body_face() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(box_document(), "Box");
        // The box's top face, at y = 10.
        let body = &shell.regen.bodies[0];
        let (face, _) = body
            .solid
            .faces()
            .find(|(f, data)| match body.solid.face_surface(*f) {
                Some(c360_topology::geom::FaceSurface::Plane(p)) => {
                    let z = if data.same_sense {
                        p.frame.z
                    } else {
                        -p.frame.z
                    };
                    z.y > 0.999
                }
                _ => false,
            })
            .unwrap();
        let top = crate::design::topo_ref(EntityKind::Face, body.id, face.index());
        shell.selection.pick(top, PickMode::Replace);
        shell.run_id(&ctx, "create_sketch");
        let session = shell.sketch.clone().expect("sketch mode is open");
        let c360_model::FeatureKind::Sketch(data) = &shell
            .document
            .feature(session.feature)
            .unwrap()
            .feature
            .kind
        else {
            panic!("a sketch");
        };
        assert!(
            matches!(data.plane, c360_model::PlaneRef::Face(_)),
            "{:?}",
            data.plane
        );
        let frame = shell.regen.sketches[&session.feature].frame;
        assert!((frame.origin.y - 10.0).abs() < 1e-9, "{frame:?}");
        assert!((frame.z.y - 1.0).abs() < 1e-9, "the outward normal");

        // Project the face's outline into the sketch: four fixed lines and a region.
        shell.run_id(&ctx, "sketch_project");
        assert_eq!(shell.sketch.as_ref().unwrap().tool, Tool::Project);
        shell.with_sketch(&ctx, |s, cx| s.project(top, cx));
        let sketch = |shell: &Shell| match &shell
            .document
            .feature(session.feature)
            .unwrap()
            .feature
            .kind
        {
            c360_model::FeatureKind::Sketch(d) => d.clone(),
            _ => unreachable!(),
        };
        assert_eq!(sketch(&shell).projections.len(), 4);
        assert_eq!(shell.regen.sketches[&session.feature].regions.len(), 1);
        assert_eq!(shell.sketch_freedom().as_deref(), Some("Fully constrained"));
        // Projecting it again adds nothing; one undo takes all four away.
        shell.with_sketch(&ctx, |s, cx| s.project(top, cx));
        assert_eq!(sketch(&shell).projections.len(), 4);
        shell.run_action(&ctx, Action::Undo);
        assert!(sketch(&shell).projections.is_empty());
    }

    #[test]
    fn projected_edges_merge_and_follow_the_model_through_edits() {
        use c360_model::sketch::ProjectedCurve;
        let ctx = egui::Context::default();
        let mut shell = Shell::new(box_document(), "Box");
        let height = match &shell
            .document
            .feature(shell.document.timeline()[1])
            .unwrap()
            .feature
            .kind
        {
            c360_model::FeatureKind::Extrude(e) => match e.extent {
                c360_model::feature::ExtrudeExtent::Distance { distance } => distance,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        };
        // Sketch on the front (XY) plane; the box's side face at x = 40 is square to it.
        shell.selection.pick(
            EntityRef::new(
                EntityKind::Construction,
                crate::design::origin_node(crate::design::OriginItem::Plane(
                    c360_model::naming::OriginPlane::XY,
                )),
            ),
            PickMode::Replace,
        );
        shell.run_id(&ctx, "sketch_project");
        let feature = shell.sketch.as_ref().unwrap().feature;
        let body = &shell.regen.bodies[0];
        let (face, _) = body
            .solid
            .faces()
            .find(|(f, data)| match body.solid.face_surface(*f) {
                Some(c360_topology::geom::FaceSurface::Plane(p)) => {
                    let z = if data.same_sense {
                        p.frame.z
                    } else {
                        -p.frame.z
                    };
                    z.x > 0.999
                }
                _ => false,
            })
            .unwrap();
        let side = crate::design::topo_ref(EntityKind::Face, body.id, face.index());
        let mut message = None;
        let mut session = shell.sketch.take().unwrap();
        session.project(
            side,
            &mut SketchContext {
                document: &mut shell.document,
                regen: &shell.regen,
                message: &mut message,
            },
        );
        shell.sketch = Some(session);
        shell.sync();
        assert!(
            message.as_deref().is_some_and(|m| m.contains("left out")),
            "{message:?}"
        );
        let data = |shell: &Shell| match &shell.document.feature(feature).unwrap().feature.kind {
            c360_model::FeatureKind::Sketch(d) => d.clone(),
            _ => unreachable!(),
        };
        let d = data(&shell);
        assert_eq!(
            d.projections.len(),
            1,
            "the two vertical edges give one line"
        );
        let line_at = |d: &c360_model::sketch::SketchData, h: f64| {
            let at = d.projected_curve(d.projections[0].curve).unwrap();
            let want = ProjectedCurve::Line {
                start: [40.0, 0.0],
                end: [40.0, h],
            };
            at.same_as(&want, 1e-9)
        };
        assert!(line_at(&d, 10.0));

        // The box grows: the shown line follows, and the next sketch edit stores it.
        shell
            .document
            .set_parameter_expression(height, "15 mm")
            .unwrap();
        shell.sync();
        let g = &shell.regen.sketches[&feature];
        let shown = g.point(match d.curve(d.projections[0].curve) {
            Some(c360_model::sketch::SketchCurve::Line { start, end }) => {
                if d.point(*start).unwrap().y > 5.0 {
                    *start
                } else {
                    *end
                }
            }
            _ => unreachable!(),
        });
        assert!((shown.unwrap().y - 15.0).abs() < 1e-9, "{shown:?}");
        crate::sketch::edit_sketch(
            &mut shell.document,
            &shell.regen,
            feature,
            "Point",
            |_, d| {
                d.add_point(5.0, 5.0);
                Ok(())
            },
        )
        .unwrap();
        assert!(line_at(&data(&shell), 15.0));
    }

    #[test]
    fn create_sketch_on_a_selected_plane_opens_sketch_mode() {
        use crate::design::{OriginItem, origin_node};
        use c360_model::naming::OriginPlane;
        let ctx = egui::Context::default();
        let mut shell = Shell::default();
        shell.selection.pick(
            EntityRef::new(
                EntityKind::Construction,
                origin_node(OriginItem::Plane(OriginPlane::XZ)),
            ),
            PickMode::Replace,
        );
        shell.run_id(&ctx, "line");
        let session = shell.sketch.clone().expect("sketch mode is open");
        assert_eq!(
            session.tool,
            Tool::Line,
            "the tool that asked for a plane starts"
        );
        assert_eq!(shell.visible_tab(), RibbonTab::Sketch);
        assert_eq!(shell.design.timeline.len(), 1);
        assert_eq!(shell.sketch_freedom().as_deref(), Some("Fully constrained"));
        assert_eq!(
            shell.take_view_request(),
            Some(ViewRequest::LookAtSketch(session.feature))
        );

        shell.run_id(&ctx, "finish_sketch");
        assert!(shell.sketch.is_none());
        assert_eq!(shell.visible_tab(), RibbonTab::Solid);

        // Editing it again from the timeline reopens sketch mode; undo removes it.
        let id = shell.document.timeline()[0];
        shell.edit_feature(&ctx, id);
        assert!(shell.sketch.is_some());
        shell.run_action(&ctx, Action::Undo);
        assert!(
            shell.sketch.is_none(),
            "the sketch is gone, so is sketch mode"
        );
        assert!(shell.design.timeline.is_empty());
    }

    #[test]
    fn editing_an_earlier_sketch_rolls_back_and_forward() {
        let ctx = egui::Context::default();
        let mut doc = sketch_document();
        let mut second = c360_model::sketch::SketchData::new(c360_model::PlaneRef::Origin {
            component: doc.root_component(),
            plane: c360_model::naming::OriginPlane::XY,
        });
        second.add_circle([0.0, 0.0], 5.0);
        doc.add_feature(c360_model::Feature {
            name: String::new(),
            component: doc.root_component(),
            kind: c360_model::FeatureKind::Sketch(second),
        })
        .unwrap();
        let mut shell = Shell::new(doc, "Test");
        let first = shell.document.timeline()[0];
        shell.edit_feature(&ctx, first);
        assert_eq!(
            shell.document.marker(),
            1,
            "rolled back to just after the sketch"
        );
        shell.run_id(&ctx, "finish_sketch");
        assert_eq!(shell.document.marker(), 2, "rolled forward again");
    }

    #[test]
    fn save_as_and_insert_dxf_round_trip_the_open_sketch() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(sketch_document(), "Test");
        shell.run_id(&ctx, "insert_dxf");
        assert_eq!(shell.take_dxf_request(), None, "needs an open sketch");

        let id = shell.document.timeline()[0];
        shell.edit_feature(&ctx, id);
        shell.run_id(&ctx, "sketch_save_dxf");
        let Some(DxfRequest::Save { file_name }) = shell.take_dxf_request() else {
            panic!("Save As DXF asks for a file");
        };
        assert!(file_name.ends_with(".dxf"), "{file_name}");
        let path = std::env::temp_dir().join(format!("c360-ui-{}.dxf", std::process::id()));
        shell.save_sketch_dxf(&ctx, &path);
        let curves = |shell: &Shell| match &shell.document.feature(id).unwrap().feature.kind {
            c360_model::FeatureKind::Sketch(d) => d
                .entities
                .values()
                .filter(|e| matches!(e, c360_model::sketch::SketchEntity::Curve { .. }))
                .count(),
            _ => 0,
        };
        assert_eq!(curves(&shell), 4);

        shell.run_id(&ctx, "insert_dxf");
        assert_eq!(shell.take_dxf_request(), Some(DxfRequest::Insert));
        shell.insert_dxf(&ctx, &path);
        std::fs::remove_file(&path).ok();
        assert_eq!(curves(&shell), 8, "the rectangle again, on top");
        shell.run_action(&ctx, Action::Undo);
        assert_eq!(curves(&shell), 4, "one undo step");
    }

    #[test]
    fn an_outside_edit_ends_a_previewing_command() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(sketch_document(), "Test");
        let sketch = shell.document.timeline()[0];
        shell.run_id(&ctx, "extrude");
        assert_eq!(shell.document.timeline().len(), 2, "previewing");
        shell.edit_document(&ctx, |d| d.rename_feature(sketch, "Base"));
        assert!(shell.active_command().is_none());
        assert_eq!(shell.document.timeline().len(), 1, "preview reverted");
        assert_eq!(shell.design.timeline[0].name, "Base", "the rename kept");
        shell.run_action(&ctx, Action::Undo);
        assert_eq!(shell.design.timeline[0].name, "Sketch1");
    }

    #[test]
    fn editing_the_previewed_feature_cancels_cleanly() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(sketch_document(), "Test");
        shell.run_id(&ctx, "extrude");
        let preview = shell.document.timeline()[1];
        shell.edit_feature(&ctx, preview);
        assert!(shell.active_command().is_none());
        assert_eq!(shell.document.timeline().len(), 1);
    }

    #[test]
    fn deleting_a_face_never_deletes_a_feature() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(sketch_document(), "Test");
        let sketch = shell.document.timeline()[0];
        // A face id that happens to fall in the feature-row range.
        shell.selection.pick(
            EntityRef::new(EntityKind::Face, crate::design::feature_node(sketch)),
            PickMode::Replace,
        );
        shell.delete_selection(&ctx);
        assert_eq!(shell.document.timeline().len(), 1);
    }

    #[test]
    fn a_modeling_command_ends_sketch_mode() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(sketch_document(), "Test");
        let id = shell.document.timeline()[0];
        shell.edit_feature(&ctx, id);
        assert!(shell.sketch.is_some());
        shell.run_id(&ctx, "fillet");
        assert!(shell.sketch.is_none());
    }

    #[test]
    fn create_sketch_without_a_plane_waits_for_one() {
        let ctx = egui::Context::default();
        let mut shell = Shell::default();
        shell.run_id(&ctx, "create_sketch");
        assert!(shell.sketch_owns_viewport());
        assert!(shell.sketch.is_none());
        assert!(shell.sketch_hint().unwrap().contains("select a plane"));
        run_frame(&mut shell, &ctx, key_press(egui::Key::Escape));
        assert!(!shell.sketch_owns_viewport(), "Esc cancels");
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
            autosave_minutes: 7,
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
