//! The status bar: the current prompt or last message, selection summary, filter, units
//! and UI zoom.

use egui::{Align, Layout, RichText};

use super::Shell;
use crate::icons;
use crate::theme::Palette;

/// How long a message stays before the prompt returns, in seconds.
const MESSAGE_SECONDS: f64 = 6.0;

pub(super) fn show(shell: &mut Shell, ui: &mut egui::Ui) {
    let palette = Palette::current(ui.ctx());
    let now = ui.input(|i| i.time);
    egui::Panel::bottom("status_bar")
        .exact_size(22.0)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(palette.app_bar)
                .inner_margin(egui::Margin::symmetric(8, 2)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let message = shell
                    .message
                    .as_ref()
                    .filter(|m| now - m.time < MESSAGE_SECONDS);
                let text = match (message, shell.active_command()) {
                    (Some(m), _) => m.text.clone(),
                    (None, Some(cmd)) => cmd.hint(),
                    (None, None) => shell
                        .motion_status()
                        .or_else(|| shell.sketch_hint())
                        .unwrap_or_else(|| "Select an object or choose a command".to_owned()),
                };
                ui.label(RichText::new(text).small().color(palette.text));
                if message.is_some() {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs(1));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let zoom = ui.ctx().zoom_factor();
                    ui.label(RichText::new(format!("{:.0}%", zoom * 100.0)).small())
                        .on_hover_text("UI scale (Ctrl + / Ctrl - / Ctrl 0)");
                    ui.separator();
                    ui.label(RichText::new(shell.design.units.symbol()).small())
                        .on_hover_text("Document units");
                    ui.separator();
                    if let Some(dof) = shell.sketch_freedom() {
                        ui.label(RichText::new(dof).small())
                            .on_hover_text("Degrees of freedom left in the sketch");
                        ui.separator();
                    }
                    let filter = shell.selection.filter();
                    if filter != crate::selection::SelectionFilter::ALL {
                        ui.label(
                            RichText::new(format!("{} {}", icons::FUNNEL, filter.describe()))
                                .small()
                                .color(palette.accent),
                        )
                        .on_hover_text("Selection filter");
                        ui.separator();
                    }
                    ui.label(RichText::new(shell.selection.summary()).small());
                });
            });
        });
}
