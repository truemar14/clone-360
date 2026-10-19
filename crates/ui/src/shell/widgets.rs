//! Small widgets shared by the shell panels.

use egui::{Color32, Response, RichText, Ui, Vec2};

use crate::theme::Palette;

/// A frameless icon button that highlights on hover, like Fusion's toolbar buttons.
pub fn icon_button(ui: &mut Ui, icon: &str, size: f32, color: Color32, tooltip: &str) -> Response {
    let button = egui::Button::new(RichText::new(icon).size(size).color(color))
        .frame_when_inactive(false)
        .min_size(Vec2::splat(size + 8.0));
    ui.add(button).on_hover_text(tooltip)
}

/// An icon button that shows a pressed state.
pub fn toggle_icon(ui: &mut Ui, on: &mut bool, icon: &str, tooltip: &str) -> Response {
    let palette = Palette::current(ui.ctx());
    let color = if *on { palette.accent } else { palette.text };
    let button = egui::Button::new(RichText::new(icon).size(16.0).color(color))
        .frame_when_inactive(*on)
        .selected(*on)
        .min_size(Vec2::splat(24.0));
    let response = ui.add(button).on_hover_text(tooltip);
    if response.clicked() {
        *on = !*on;
    }
    response
}

/// A panel title strip such as "BROWSER", with an optional collapse button on the right.
/// Returns `true` when the collapse button was clicked.
pub fn panel_header(ui: &mut Ui, title: &str, collapse_icon: Option<&str>) -> bool {
    let palette = Palette::current(ui.ctx());
    let mut clicked = false;
    egui::Frame::new()
        .fill(palette.panel_header)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(title)
                        .small()
                        .strong()
                        .color(palette.text_weak),
                );
                if let Some(icon) = collapse_icon {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        clicked =
                            icon_button(ui, icon, 12.0, palette.text_weak, "Collapse").clicked();
                    });
                }
            });
        });
    clicked
}
