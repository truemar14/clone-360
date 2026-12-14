//! The 3D viewport panel: egui input → camera navigation, picking and selection, and the
//! egui-wgpu paint callback that draws `c360_render`'s scene.
//!
//! Rendering happens in two steps per frame, matching [`ViewportRenderer`]: the callback's
//! `prepare` records the 3D pass into the renderer's own MSAA targets, and `paint`
//! composites the result into egui's render pass behind any widgets drawn on top.
//!
//! Mouse bindings are Fusion 360's (see [`NavigationController`]): middle drag pans,
//! Shift + middle drag orbits, the wheel zooms about the cursor and a middle double-click
//! fits the view. Left click selects (Ctrl or Shift toggles), and the ViewCube in the
//! corner turns to the clicked face, edge or corner or orbits when dragged.

use std::collections::BTreeSet;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use c360_render::glam::{DVec2, DVec3};
use c360_render::{
    Camera, FrameInput, InstanceId, Modifiers, NavAction, NavigationController, OrbitMode, PickHit,
    PickOptions, PointerButton, Projection, Scene, SceneItem, StandardView, ViewOptions,
    ViewportRenderer, VisualStyle, pick, view_cube_hit,
};
use egui_wgpu::wgpu;

use crate::shell::{NavMode, ViewRequest, ViewSettings, VisualStyle as ShellStyle};

/// Sample count of egui's own render pass, which the composite step draws into. eframe
/// is started without MSAA (`NativeOptions::multisampling` = 0).
const EGUI_SAMPLES: u32 = 1;

/// What happened in the viewport this frame.
#[derive(Debug)]
pub struct ViewportResponse {
    /// The egui response of the viewport area (for context menus and overlays).
    pub response: egui::Response,
    /// The item under the cursor, if any.
    pub hovered: Option<PickHit>,
    /// A primary click outside the ViewCube: what was under it (if anything) and whether
    /// Ctrl or Shift was held. The caller decides what the click selects.
    pub click: Option<(Option<PickHit>, bool)>,
    /// A finished window selection: a left drag across empty canvas in Select mode.
    pub window: Option<WindowPick>,
    /// Cursor position in physical pixels from the viewport's top-left, if over it.
    pub cursor: Option<DVec2>,
    /// Viewport size in physical pixels.
    pub size: DVec2,
    /// A left drag that moves a component (see [`ViewportPanel::draggable`]).
    pub drag: Option<BodyDrag>,
}

/// A left drag on a draggable component. Rays are `(origin, unit direction)` in model
/// space, through the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BodyDrag {
    /// The drag started on `hit`; `forward` is the camera's view direction.
    Start { hit: PickHit, forward: DVec3 },
    /// The pointer moved.
    Move { ray: (DVec3, DVec3) },
    /// The button was released.
    End,
}

/// A rectangle dragged in the viewport to select what lies inside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowPick {
    /// One corner, in physical pixels from the viewport's top-left.
    pub min: DVec2,
    /// The opposite corner.
    pub max: DVec2,
    /// Dragged right to left: select what the rectangle touches, not only what lies fully
    /// inside it (Fusion's crossing selection).
    pub crossing: bool,
    /// Ctrl or Shift was held: add to the selection instead of replacing it.
    pub add: bool,
}

/// Smallest drag, in points, that counts as a window selection rather than a click.
const WINDOW_MIN_DRAG: f32 = 4.0;

/// The viewport panel. See the [module docs](self).
#[derive(Debug)]
pub struct ViewportPanel {
    scene: Arc<RwLock<Scene>>,
    camera: Camera,
    navigation: NavigationController,
    /// Display settings (visual style, grid, ViewCube).
    pub options: ViewOptions,
    /// Picking tolerances and filters.
    pub pick_options: PickOptions,
    hovered: Option<PickHit>,
    hover_key: Option<HoverKey>,
    hover_cache: Option<PickHit>,
    cube_drag: bool,
    fitted: bool,
    /// What a primary-button drag does outside the ViewCube (the navigation bar's mode).
    primary_drag: Option<NavAction>,
    /// The navigation bar settings last applied, so the camera and options are only
    /// overwritten when the user changes them there.
    applied_settings: Option<ViewSettings>,
    /// The item most recently added to the selection by a click (Look At prefers it).
    last_selected: Option<SceneItem>,
    /// Whether a left drag over empty canvas draws a selection window. The app turns it
    /// off while sketch mode owns the canvas.
    pub window_select: bool,
    /// Where the current window-selection drag started, in points.
    window_start: Option<egui::Pos2>,
    /// The last pointer position of the window drag.
    window_end: Option<egui::Pos2>,
    /// Scene instances that a left drag moves instead of starting a selection window
    /// (bodies of components that are not grounded). The app keeps it up to date.
    pub draggable: BTreeSet<InstanceId>,
    /// A component drag is in progress.
    body_drag: bool,
}

/// Inputs of the last hover pick.
#[derive(Debug, Clone, PartialEq)]
struct HoverKey {
    cursor: DVec2,
    camera: Camera,
    revision: u64,
    options: PickOptions,
}

impl ViewportPanel {
    /// Create the panel and register its GPU renderer with eframe's wgpu renderer.
    ///
    /// The scene starts empty; the app fills it from the regenerated document through
    /// [`ViewportPanel::scene_mut`].
    pub fn new(render_state: &egui_wgpu::RenderState) -> Self {
        let renderer = ViewportRenderer::new(
            &render_state.device,
            render_state.target_format,
            EGUI_SAMPLES,
        );
        render_state
            .renderer
            .write()
            .callback_resources
            .insert(renderer);
        Self {
            scene: Arc::new(RwLock::new(Scene::new())),
            camera: Camera::new(),
            navigation: NavigationController::new(),
            options: ViewOptions::default(),
            pick_options: PickOptions::default(),
            hovered: None,
            hover_key: None,
            hover_cache: None,
            cube_drag: false,
            fitted: false,
            primary_drag: None,
            applied_settings: None,
            last_selected: None,
            window_select: true,
            window_start: None,
            window_end: None,
            draggable: BTreeSet::new(),
            body_drag: false,
        }
    }

    /// The scene, for reading.
    pub fn scene(&self) -> RwLockReadGuard<'_, Scene> {
        self.scene.read().unwrap_or_else(|e| e.into_inner())
    }

    /// The scene, for adding, replacing or restyling bodies and changing the selection.
    pub fn scene_mut(&self) -> RwLockWriteGuard<'_, Scene> {
        self.scene.write().unwrap_or_else(|e| e.into_inner())
    }

    /// The camera.
    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    /// The camera, for the navigation bar (standard views, projection, fit).
    pub fn camera_mut(&mut self) -> &mut Camera {
        &mut self.camera
    }

    /// The navigation settings (wheel direction, transition speed).
    pub fn navigation_mut(&mut self) -> &mut NavigationController {
        &mut self.navigation
    }

    /// Apply the navigation bar's display settings (visual style, projection, grid and
    /// the primary-drag mode). Only settings that changed since the last call are applied,
    /// so changes made through [`ViewportPanel::camera_mut`] and [`ViewportPanel::options`]
    /// stick until the user changes the bar. Returns whether anything changed (the caller
    /// should repaint).
    pub fn apply_view_settings(&mut self, settings: &ViewSettings) -> bool {
        let old = self.applied_settings.replace(*settings);
        let changed =
            |f: fn(&ViewSettings) -> bool| old.as_ref().is_none_or(|o| f(o) != f(settings));
        if old.is_none_or(|o| o.visual_style != settings.visual_style) {
            self.options.visual_style = match settings.visual_style {
                ShellStyle::Shaded => VisualStyle::Shaded,
                // Dashed hidden edges are not drawn yet; show the visible ones.
                ShellStyle::ShadedWithEdges | ShellStyle::ShadedHiddenEdges => {
                    VisualStyle::ShadedWithEdges
                }
                ShellStyle::Wireframe => VisualStyle::Wireframe,
            };
        }
        if changed(|s| s.show_grid) {
            self.options.show_grid = settings.show_grid;
        }
        if changed(|s| s.perspective) {
            self.camera.projection = if settings.perspective {
                Projection::Perspective
            } else {
                Projection::Orthographic
            };
        }
        if old.is_none_or(|o| o.nav_mode != settings.nav_mode) {
            self.primary_drag = match settings.nav_mode {
                NavMode::Select => None,
                NavMode::Orbit | NavMode::OrbitConstrained => Some(NavAction::Orbit),
                NavMode::Pan => Some(NavAction::Pan),
                NavMode::Zoom => Some(NavAction::Zoom),
            };
            // Free orbit only while that mode is chosen; turntable is the default.
            self.camera.orbit_mode = if settings.nav_mode == NavMode::Orbit {
                OrbitMode::Free
            } else {
                OrbitMode::Constrained
            };
        }
        old.as_ref() != Some(settings)
    }

    /// Carry out a one-shot camera request from the navigation bar or a shortcut.
    /// `viewport` is the viewport's size in physical pixels.
    pub fn handle_view_request(&mut self, request: ViewRequest, viewport: egui::Vec2) {
        let size = DVec2::new(
            f64::from(viewport.x.max(1.0)),
            f64::from(viewport.y.max(1.0)),
        );
        let seconds = self.navigation.transition_seconds;
        let scene = self.scene.read().unwrap_or_else(|e| e.into_inner());
        let bounds = scene.bounds();
        match request {
            ViewRequest::FitAll => {
                if let Some(b) = bounds {
                    self.camera.animate_fit(b, size, seconds);
                }
            }
            ViewRequest::Home => {
                if let Some(b) = bounds {
                    self.camera
                        .animate_to_view_fit(StandardView::Home, b, size, seconds);
                } else {
                    self.camera.animate_to_view(StandardView::Home, seconds);
                }
            }
            ViewRequest::LookAtSelection => {
                // Prefer the face clicked last, then any selected face. Planes are not in
                // the render scene yet; edges and vertices have no single view direction.
                let selected = &scene.selection.selected;
                let target = self
                    .last_selected
                    .filter(|item| selected.contains(item))
                    .into_iter()
                    .chain(selected.iter().copied())
                    .find_map(|item| match item {
                        SceneItem::Face { instance, face } => Some((
                            scene.face_normal(instance, face)?,
                            scene.face_bounds(instance, face)?,
                        )),
                        _ => None,
                    });
                match target {
                    Some((normal, face_bounds)) => {
                        self.camera
                            .animate_look_at(normal, face_bounds, size, seconds);
                    }
                    None => log::info!("Look At needs a selected flat face"),
                }
            }
            // The app resolves the sketch's plane and calls `look_at`.
            ViewRequest::LookAtSketch(_) => {}
        }
    }

    /// Whether a left drag navigates (the navigation bar's pan, orbit or zoom mode).
    pub fn primary_navigates(&self) -> bool {
        self.primary_drag.is_some()
    }

    /// Animate to look from `direction` at `bounds`, framing them.
    pub fn look_at(&mut self, direction: DVec3, bounds: c360_render::Aabb, viewport: DVec2) {
        let seconds = self.navigation.transition_seconds;
        self.camera
            .animate_look_at(direction, bounds, viewport, seconds);
        // The view is chosen; geometry appearing later must not refit it.
        self.fitted = true;
    }

    /// Draw the viewport into all of `ui`'s available space and handle its input.
    pub fn show(&mut self, ui: &mut egui::Ui) -> ViewportResponse {
        let rect = ui.max_rect();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let ppp = ui.ctx().pixels_per_point();
        let size_px = [
            (rect.width() * ppp).round().max(1.0) as u32,
            (rect.height() * ppp).round().max(1.0) as u32,
        ];
        let viewport = DVec2::new(f64::from(size_px[0]), f64::from(size_px[1]));
        let to_px = |p: egui::Pos2| {
            DVec2::new(
                f64::from((p.x - rect.min.x) * ppp),
                f64::from((p.y - rect.min.y) * ppp),
            )
        };
        let (mods, pointer_delta, scroll, dt) = ui.input(|i| {
            (
                Modifiers {
                    shift: i.modifiers.shift,
                    ctrl: i.modifiers.command || i.modifiers.ctrl,
                    alt: i.modifiers.alt,
                },
                i.pointer.delta(),
                i.smooth_scroll_delta.y,
                f64::from(i.stable_dt),
            )
        });
        let delta = DVec2::new(
            f64::from(pointer_delta.x * ppp),
            f64::from(pointer_delta.y * ppp),
        );
        let cursor = response
            .hover_pos()
            .or(response.interact_pointer_pos())
            .map(to_px);

        let bounds = self.scene().bounds();
        if !self.fitted
            && let Some(bounds) = bounds
        {
            self.camera.fit(bounds, viewport);
            self.fitted = true;
        }

        let cube_region = cursor.and_then(|c| {
            self.options
                .show_view_cube
                .then(|| view_cube_hit(&self.camera, c, size_px, ppp))
                .flatten()
        });
        let mut click = None;
        let mut drag = None;

        // Navigation drags.
        let button = [
            (egui::PointerButton::Middle, PointerButton::Middle),
            (egui::PointerButton::Primary, PointerButton::Primary),
        ]
        .into_iter()
        .find(|(b, _)| response.drag_started_by(*b));
        // A second button pressed during a navigation drag must not cancel it.
        let idle = self.navigation.active_drag().is_none();
        if let (true, Some((_, button)), Some(start)) = (idle, button, cursor) {
            if button == PointerButton::Primary && cube_region.is_some() {
                self.navigation
                    .drag_start_action(NavAction::Orbit, start, None);
                self.cube_drag = true;
            } else if button == PointerButton::Primary
                && self.primary_drag.is_none()
                && self.window_select
            {
                // From where the button went down, not where the drag was recognised.
                let origin = ui
                    .input(|i| i.pointer.press_origin())
                    .or(response.interact_pointer_pos());
                // On a component that can move, the drag moves it.
                let hit = (!self.draggable.is_empty())
                    .then(|| origin.map(to_px))
                    .flatten()
                    .and_then(|c| {
                        pick(
                            &self.scene(),
                            &self.camera,
                            c,
                            viewport,
                            &PickOptions::default(),
                        )
                    })
                    .filter(|h| item_instance(h.item).is_some_and(|i| self.draggable.contains(&i)));
                if let Some(hit) = hit {
                    self.body_drag = true;
                    drag = Some(BodyDrag::Start {
                        hit,
                        forward: self.camera.forward(),
                    });
                } else {
                    self.window_start = origin;
                }
            } else {
                // The navigation bar's mode turns a left drag into navigation.
                let action = match (button, self.primary_drag) {
                    (PointerButton::Primary, Some(action)) => Some(action),
                    _ => self.navigation.binding(button, mods),
                };
                // Orbit about the point under the cursor when there is one, as Fusion does.
                let pivot = (action == Some(NavAction::Orbit))
                    .then(|| {
                        pick(
                            &self.scene(),
                            &self.camera,
                            start,
                            viewport,
                            &PickOptions::default(),
                        )
                    })
                    .flatten()
                    .map(|hit| hit.point);
                if let Some(action) = action {
                    self.navigation.drag_start_action(action, start, pivot);
                }
            }
        }
        if self.navigation.active_drag().is_some() {
            self.navigation.drag_move(&mut self.camera, delta, viewport);
            if !(response.dragged_by(egui::PointerButton::Middle)
                || response.dragged_by(egui::PointerButton::Primary))
            {
                self.navigation.drag_end();
                self.cube_drag = false;
            }
        }

        if self.body_drag && drag.is_none() {
            if response.dragged_by(egui::PointerButton::Primary) {
                if let Some(c) = cursor
                    && delta != DVec2::ZERO
                {
                    drag = Some(BodyDrag::Move {
                        ray: self.camera.ray(c, viewport),
                    });
                }
            } else {
                self.body_drag = false;
                drag = Some(BodyDrag::End);
            }
        }

        let mut window = None;
        let mut window_rect = None;
        if let Some(start) = self.window_start {
            // The pointer may leave the canvas mid-drag (or have no position on the
            // release frame there): keep the last position seen, clamped to the canvas.
            if let Some(p) = response
                .interact_pointer_pos()
                .or(ui.input(|i| i.pointer.latest_pos()))
            {
                self.window_end = Some(response.rect.clamp(p));
            }
            let dragging = response.dragged_by(egui::PointerButton::Primary);
            let end = self.window_end.unwrap_or(start);
            let r = egui::Rect::from_two_pos(start, end);
            let crossing = end.x < start.x;
            if dragging {
                window_rect = Some((r, crossing));
                ui.ctx().request_repaint();
            } else {
                if r.width().max(r.height()) >= WINDOW_MIN_DRAG {
                    window = Some(WindowPick {
                        min: to_px(r.min),
                        max: to_px(r.max),
                        crossing,
                        add: mods.ctrl || mods.shift,
                    });
                }
                self.window_start = None;
                self.window_end = None;
            }
        }

        if response.hovered()
            && scroll != 0.0
            && let Some(c) = cursor
        {
            // egui reports wheel motion in points; one notch is about 40 points.
            self.navigation
                .scroll(&mut self.camera, f64::from(scroll) / 40.0, c, viewport);
        }
        if response.double_clicked_by(egui::PointerButton::Middle) {
            let bounds = self.scene().bounds();
            self.navigation
                .double_click(&mut self.camera, PointerButton::Middle, bounds, viewport);
        }

        // Clicks: the ViewCube first, then selection.
        if response.clicked_by(egui::PointerButton::Primary) {
            if let Some(region) = cube_region {
                self.camera
                    .animate_to_direction(region.direction(), self.navigation.transition_seconds);
            } else {
                let hit = cursor.and_then(|c| {
                    pick(&self.scene(), &self.camera, c, viewport, &self.pick_options)
                });
                if let Some(h) = hit {
                    self.last_selected = Some(h.item);
                }
                click = Some((hit, mods.ctrl || mods.shift));
            }
        }

        // Hover highlight (skipped while navigating, where it would only flicker).
        let navigating = self.navigation.active_drag().is_some() || self.camera.is_animating();
        self.hovered = match cursor {
            Some(c) if !navigating && cube_region.is_none() && response.hovered() => {
                // Re-pick only when something that affects the answer changed; egui repaints
                // for many reasons and a pick scans every edge in the scene.
                let key = HoverKey {
                    cursor: c,
                    camera: self.camera.clone(),
                    revision: self.scene().revision(),
                    options: self.pick_options,
                };
                if self.hover_key.as_ref() != Some(&key) {
                    let hit = pick(&self.scene(), &self.camera, c, viewport, &self.pick_options);
                    self.hover_cache = hit;
                    self.hover_key = Some(key);
                }
                self.hover_cache
            }
            _ => None,
        };
        let hovered_item: Option<SceneItem> = self.hovered.map(|h| h.item);
        {
            let mut scene = self.scene_mut();
            if scene.selection.hovered != hovered_item {
                scene.selection.hovered = hovered_item;
            }
        }
        self.options.view_cube_hover = if navigating && !self.cube_drag {
            None
        } else {
            cube_region
        };

        if self.camera.update(dt) {
            ui.ctx().request_repaint();
        }

        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            ViewportCallback {
                scene: self.scene.clone(),
                camera: self.camera.clone(),
                options: self.options,
                size: size_px,
                pixels_per_point: ppp,
            },
        ));

        // The selection window goes on top of the 3D view, so after its paint callback.
        if let Some((r, crossing)) = window_rect {
            let painter = ui.painter_at(rect);
            if crossing {
                let green = egui::Color32::from_rgb(40, 160, 60);
                painter.rect_filled(r, 0.0, green.gamma_multiply(0.12));
                let stroke = egui::Stroke::new(1.0, green);
                let c = [
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                ];
                for i in 0..4 {
                    painter.extend(egui::Shape::dashed_line(
                        &[c[i], c[(i + 1) % 4]],
                        stroke,
                        6.0,
                        4.0,
                    ));
                }
            } else {
                let accent = egui::Color32::from_rgb(0, 120, 215);
                painter.rect_filled(r, 0.0, accent.gamma_multiply(0.12));
                painter.rect_stroke(
                    r,
                    0.0,
                    egui::Stroke::new(1.0, accent),
                    egui::StrokeKind::Inside,
                );
            }
        }

        ViewportResponse {
            response,
            hovered: self.hovered,
            click,
            window,
            cursor,
            size: viewport,
            drag,
        }
    }
}

/// The scene instance an item belongs to (curves belong to none).
fn item_instance(item: SceneItem) -> Option<InstanceId> {
    match item {
        SceneItem::Body(i)
        | SceneItem::Face { instance: i, .. }
        | SceneItem::Edge { instance: i, .. }
        | SceneItem::Vertex { instance: i, .. } => Some(i),
        SceneItem::Curve { .. } => None,
    }
}

/// Per-frame snapshot handed to egui-wgpu.
struct ViewportCallback {
    scene: Arc<RwLock<Scene>>,
    camera: Camera,
    options: ViewOptions,
    size: [u32; 2],
    pixels_per_point: f32,
}

impl egui_wgpu::CallbackTrait for ViewportCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(renderer) = resources.get_mut::<ViewportRenderer>() else {
            return Vec::new();
        };
        let scene = self.scene.read().unwrap_or_else(|e| e.into_inner());
        renderer.prepare(
            device,
            queue,
            egui_encoder,
            &FrameInput {
                scene: &scene,
                camera: &self.camera,
                options: &self.options,
                size: self.size,
                pixels_per_point: self.pixels_per_point,
            },
        );
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(renderer) = resources.get::<ViewportRenderer>() {
            renderer.paint(render_pass);
        }
    }
}
