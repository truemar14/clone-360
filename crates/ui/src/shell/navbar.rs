//! The navigation bar at the bottom of the viewport: orbit, look at, pan, zoom, fit,
//! display settings, grid and snaps, and viewport layout.
//!
//! It only records the user's choices in [`ViewSettings`] and posts [`ViewRequest`]s;
//! the viewport (in `render`) reads both each frame.

use egui::{RichText, Vec2};

use super::Shell;
use super::widgets::icon_button;
use crate::icons;
use crate::theme::Palette;

/// What a primary-button drag in the viewport does.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum NavMode {
    /// Select (default): drags do window selection.
    #[default]
    Select,
    /// Orbit around the pivot.
    Orbit,
    /// Constrained orbit (turntable).
    OrbitConstrained,
    /// Pan.
    Pan,
    /// Zoom.
    Zoom,
}

/// How bodies are drawn.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum VisualStyle {
    /// Shaded faces with visible edges (Fusion's default).
    #[default]
    ShadedWithEdges,
    /// Shaded faces only.
    Shaded,
    /// Shaded with hidden edges drawn dashed.
    ShadedHiddenEdges,
    /// Edges only.
    Wireframe,
}

impl VisualStyle {
    /// All styles, in menu order.
    pub const ALL: [Self; 4] = [
        Self::ShadedWithEdges,
        Self::Shaded,
        Self::ShadedHiddenEdges,
        Self::Wireframe,
    ];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            Self::ShadedWithEdges => "Shaded with Visible Edges Only",
            Self::Shaded => "Shaded",
            Self::ShadedHiddenEdges => "Shaded with Hidden Edges",
            Self::Wireframe => "Wireframe",
        }
    }
}

/// Viewport display settings chosen in the navigation bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewSettings {
    /// Primary-drag behaviour.
    pub nav_mode: NavMode,
    /// Body display style.
    pub visual_style: VisualStyle,
    /// Perspective (true) or orthographic projection.
    pub perspective: bool,
    /// Draw the ground grid.
    pub show_grid: bool,
    /// Snap sketch input to the grid.
    pub snap_to_grid: bool,
    /// Use incremental moves for manipulators.
    pub incremental_move: bool,
    /// Ground shadow and reflections.
    pub ground_shadow: bool,
    /// Show the four-viewport layout.
    pub multiple_views: bool,
}

impl Default for ViewSettings {
    fn default() -> Self {
        Self {
            nav_mode: NavMode::Select,
            visual_style: VisualStyle::ShadedWithEdges,
            perspective: true,
            show_grid: true,
            snap_to_grid: false,
            incremental_move: false,
            ground_shadow: true,
            multiple_views: false,
        }
    }
}

/// One-shot camera requests for the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewRequest {
    /// Zoom to fit everything visible.
    FitAll,
    /// Look straight at the selected face or plane.
    LookAtSelection,
    /// Return to the home view.
    Home,
    /// Look straight at a sketch's plane (entering sketch mode).
    LookAtSketch(c360_model::FeatureId),
}

pub(super) fn show(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    let palette = Palette::current(ctx);
    egui::Area::new(egui::Id::unique("navigation_bar"))
        .fixed_pos(viewport.center_bottom() - Vec2::new(0.0, 12.0))
        .pivot(egui::Align2::CENTER_BOTTOM)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(palette.overlay)
                .stroke(egui::Stroke::new(1.0, palette.border))
                .corner_radius(4)
                .inner_margin(egui::Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        navigation(shell, ui, palette);
                        ui.separator();
                        display_settings(shell, ui);
                        grid_settings(shell, ui);
                        viewports(shell, ui);
                    });
                });
        });
}

fn mode_button(shell: &mut Shell, ui: &mut egui::Ui, mode: NavMode, icon: &str, tip: &str) {
    let palette = Palette::current(ui.ctx());
    let on = shell.view.nav_mode == mode;
    let color = if on { palette.accent } else { palette.text };
    let response = ui
        .add(
            egui::Button::new(RichText::new(icon).size(16.0).color(color))
                .frame_when_inactive(on)
                .selected(on)
                .min_size(Vec2::splat(26.0)),
        )
        .on_hover_text(tip);
    if response.clicked() {
        shell.view.nav_mode = if on { NavMode::Select } else { mode };
    }
}

fn navigation(shell: &mut Shell, ui: &mut egui::Ui, palette: &Palette) {
    mode_button(
        shell,
        ui,
        NavMode::Orbit,
        icons::ARROW_CLOCKWISE,
        "Orbit (Shift+middle drag)",
    );
    mode_button(
        shell,
        ui,
        NavMode::OrbitConstrained,
        icons::PLANET,
        "Constrained Orbit",
    );
    if icon_button(ui, icons::CUBE_FOCUS, 16.0, palette.text, "Look At").clicked() {
        shell.request_view(ViewRequest::LookAtSelection);
    }
    mode_button(shell, ui, NavMode::Pan, icons::HAND, "Pan (middle drag)");
    mode_button(
        shell,
        ui,
        NavMode::Zoom,
        icons::MAGNIFYING_GLASS_PLUS,
        "Zoom (scroll)",
    );
    if icon_button(ui, icons::CORNERS_OUT, 16.0, palette.text, "Fit (F6)").clicked() {
        shell.request_view(ViewRequest::FitAll);
    }
}

fn display_settings(shell: &mut Shell, ui: &mut egui::Ui) {
    ui.menu_button(RichText::new(icons::MONITOR).size(16.0), |ui| {
        ui.menu_button("Visual Style", |ui| {
            for style in VisualStyle::ALL {
                ui.radio_value(&mut shell.view.visual_style, style, style.label());
            }
        });
        ui.menu_button("Camera", |ui| {
            ui.radio_value(&mut shell.view.perspective, false, "Orthographic");
            ui.radio_value(&mut shell.view.perspective, true, "Perspective");
        });
        ui.checkbox(&mut shell.view.ground_shadow, "Ground Shadow");
    })
    .response
    .on_hover_text("Display Settings");
}

fn grid_settings(shell: &mut Shell, ui: &mut egui::Ui) {
    ui.menu_button(RichText::new(icons::GRID_FOUR).size(16.0), |ui| {
        ui.checkbox(&mut shell.view.show_grid, "Layout Grid");
        ui.checkbox(&mut shell.view.snap_to_grid, "Snap to Grid");
        ui.checkbox(&mut shell.view.incremental_move, "Incremental Move");
    })
    .response
    .on_hover_text("Grid and Snaps");
}

fn viewports(shell: &mut Shell, ui: &mut egui::Ui) {
    ui.menu_button(RichText::new(icons::SQUARES_FOUR).size(16.0), |ui| {
        ui.radio_value(&mut shell.view.multiple_views, false, "Single View");
        ui.radio_value(&mut shell.view.multiple_views, true, "Multiple Views");
    })
    .response
    .on_hover_text("Viewports");
}
