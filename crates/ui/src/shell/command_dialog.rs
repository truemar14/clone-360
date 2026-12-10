//! The floating command dialog for the running command (Fusion's "EXTRUDE" panel).

use egui::{RichText, Vec2};

use super::Shell;
use crate::command::CommandContext;
use crate::icons;
use crate::theme::Palette;

const WIDTH: f32 = 300.0;

pub(super) fn show(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    let Some(mut cmd) = shell.active.take() else {
        return;
    };
    let palette = Palette::current(ctx);
    let spec = cmd.spec();
    let title = RichText::new(format!("{}  {}", spec.icon, spec.name.to_uppercase()))
        .strong()
        .size(12.0);
    let mut ok = false;
    let mut cancel = false;
    let mut message = None;
    egui::Window::new(title)
        .id(egui::Id::unique("command_dialog"))
        .default_pos(viewport.right_top() + Vec2::new(-WIDTH - 24.0, 16.0))
        .default_width(WIDTH)
        .collapsible(true)
        .resizable(false)
        .constrain_to(viewport)
        .show(ctx, |ui| {
            ui.set_min_width(WIDTH - 20.0);
            // Framed inputs inside dialogs; the toolbar keeps frameless buttons.
            ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, palette.border);
            if !spec.tooltip.is_empty() {
                ui.label(RichText::new(spec.tooltip).small().color(palette.text_weak));
                ui.add_space(4.0);
            }
            cmd.update(
                ui,
                &mut CommandContext {
                    regen: &shell.regen,
                    design: &shell.design,
                    document: &mut shell.document,
                    selection: &mut shell.selection,
                    message: &mut message,
                },
            );
            ui.add_space(6.0);
            if let Some(error) = &shell.command_error {
                ui.colored_label(palette.error, format!("{} {error}", icons::WARNING));
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::QUESTION).color(palette.text_weak))
                    .on_hover_text("Enter: OK  ·  Esc: Cancel");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    cancel = ui.button("Cancel").clicked();
                    let valid = cmd.validate(&shell.design);
                    let button = egui::Button::new(RichText::new("OK").color(egui::Color32::WHITE))
                        .fill(palette.accent)
                        .min_size(Vec2::new(60.0, 0.0));
                    let response = ui.add_enabled(valid.is_ok(), button);
                    let response = match &valid {
                        Err(e) => response.on_disabled_hover_text(e.to_string()),
                        Ok(()) => response,
                    };
                    ok = response.clicked();
                });
            });
        });
    if let Some(m) = message {
        shell.notify(ctx, m);
    }
    // Commands may edit the document while their dialog is open (live previews).
    shell.sync();
    shell.active = Some(cmd);
    if cancel {
        shell.cancel_active();
    } else if ok {
        shell.commit_active(ctx);
    }
}
