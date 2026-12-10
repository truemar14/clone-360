//! The toolbar: workspace selector, ribbon tabs and grouped command buttons.

use egui::{Color32, RichText, Vec2};

use super::Shell;
use crate::command::keymap::format_shortcut;
use crate::command::{CommandSpec, RibbonTab, Workspace, registry};
use crate::icons;
use crate::selection::EntityKind;
use crate::theme::Palette;

/// Icon colour per ribbon group, echoing Fusion's colour-coded toolbar.
pub(super) fn group_color(group: &str, palette: &Palette) -> Color32 {
    match group {
        "CREATE" | "PREPARE" | "MAKE" => palette.accent,
        "MODIFY" | "CONSTRUCT" => Color32::from_rgb(0xE0, 0x7B, 0x1A),
        "ASSEMBLE" => Color32::from_rgb(0x3F, 0xA3, 0x5B),
        "INSERT" | "ADD-INS" => Color32::from_rgb(0x8E, 0x5B, 0xC8),
        "CONSTRAINTS" => Color32::from_rgb(0x2E, 0x9E, 0x9E),
        "FINISH SKETCH" => Color32::from_rgb(0x3F, 0xA3, 0x5B),
        _ => palette.text,
    }
}

pub(super) fn show(shell: &mut Shell, ui: &mut egui::Ui) {
    let palette = Palette::current(ui.ctx());
    egui::Panel::top("toolbar")
        .exact_size(78.0)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(palette.toolbar)
                .stroke(egui::Stroke::new(1.0, palette.border))
                .inner_margin(egui::Margin::symmetric(6, 2)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                workspace_selector(shell, ui, palette);
                ui.separator();
                ui.vertical(|ui| {
                    tabs(shell, ui, palette);
                    if shell.workspace.available() {
                        groups(shell, ui, palette);
                    } else {
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new(format!(
                                "{} The {} workspace is not available yet. Switch back to DESIGN.",
                                icons::INFO,
                                shell.workspace.label()
                            ))
                            .color(palette.text_weak),
                        );
                    }
                });
            });
        });
}

fn workspace_selector(shell: &mut Shell, ui: &mut egui::Ui, palette: &Palette) {
    ui.vertical(|ui| {
        ui.add_space(10.0);
        let text = RichText::new(format!(
            "{}  {}",
            shell.workspace.label(),
            icons::CARET_DOWN
        ))
        .strong()
        .size(13.0)
        .color(palette.text);
        let button = egui::Button::new(text).min_size(Vec2::new(118.0, 44.0));
        let response = ui.add(button).on_hover_text("Change workspace");
        egui::Popup::menu(&response).show(|ui| {
            for ws in Workspace::ALL {
                let label = if ws.available() {
                    ws.label().to_owned()
                } else {
                    format!("{} (coming later)", ws.label())
                };
                if ui.selectable_label(shell.workspace == ws, label).clicked() {
                    shell.workspace = ws;
                    ui.close();
                }
            }
        });
    });
}

fn tabs(shell: &mut Shell, ui: &mut egui::Ui, palette: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let sketching = shell.design.active_sketch.is_some();
        let visible = shell.visible_tab();
        let tabs = RibbonTab::STANDARD
            .into_iter()
            .chain(sketching.then_some(RibbonTab::Sketch));
        for tab in tabs {
            let selected = visible == tab;
            let enabled = shell.workspace.available() && (!sketching || tab == RibbonTab::Sketch);
            let color = if selected {
                palette.accent
            } else {
                palette.text_weak
            };
            let label = RichText::new(tab.label()).size(11.0).strong().color(color);
            let response =
                ui.add_enabled(enabled, egui::Button::new(label).frame_when_inactive(false));
            if selected {
                let r = response.rect;
                ui.painter().hline(
                    r.x_range(),
                    r.bottom(),
                    egui::Stroke::new(2.0, palette.accent),
                );
            }
            if response.clicked() && tab != RibbonTab::Sketch {
                shell.tab = tab;
            }
        }
    });
}

fn groups(shell: &mut Shell, ui: &mut egui::Ui, palette: &Palette) {
    let tab = shell.visible_tab();
    ui.horizontal(|ui| {
        for (i, group) in registry::groups(tab).into_iter().enumerate() {
            if i > 0 {
                ui.separator();
            }
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    for spec in registry::in_group(tab, group).filter(|c| c.promoted) {
                        command_button(shell, ui, spec, group_color(group, palette));
                    }
                });
                group_menu(shell, ui, tab, group, palette);
            });
        }
    });
}

fn command_button(
    shell: &mut Shell,
    ui: &mut egui::Ui,
    spec: &'static CommandSpec,
    color: Color32,
) {
    let active = shell
        .active_command()
        .is_some_and(|c| c.spec().id == spec.id)
        || shell.sketch_tool_command() == Some(spec.id);
    let button = egui::Button::new(RichText::new(spec.icon).size(20.0).color(color))
        .frame_when_inactive(active)
        .selected(active)
        .min_size(Vec2::new(30.0, 28.0));
    let shortcut = shell.keymap.shortcut_for(spec.id);
    let response = ui.add(button).on_hover_ui(|ui| tooltip(ui, spec, shortcut));
    if response.clicked() {
        let ctx = ui.ctx().clone();
        shell.run(&ctx, spec);
    }
}

fn tooltip(ui: &mut egui::Ui, spec: &CommandSpec, shortcut: Option<egui::KeyboardShortcut>) {
    ui.horizontal(|ui| {
        ui.strong(spec.name);
        if let Some(shortcut) = shortcut {
            ui.weak(format_shortcut(&shortcut));
        }
    });
    if !spec.tooltip.is_empty() {
        ui.label(spec.tooltip);
    }
}

fn group_menu(
    shell: &mut Shell,
    ui: &mut egui::Ui,
    tab: RibbonTab,
    group: &'static str,
    palette: &Palette,
) {
    let label = RichText::new(format!("{group} {}", icons::CARET_DOWN))
        .size(10.0)
        .color(palette.text_weak);
    ui.menu_button(label, |ui| {
        ui.set_min_width(220.0);
        let color = group_color(group, palette);
        for spec in registry::in_group(tab, group) {
            let atoms = (
                RichText::new(spec.icon).color(color),
                RichText::new(spec.name).color(palette.text),
            );
            let shortcut = shell.keymap.shortcut_for(spec.id);
            let mut button = egui::Button::new(atoms).frame_when_inactive(false);
            if let Some(shortcut) = shortcut {
                button = button
                    .right_text(RichText::new(format_shortcut(&shortcut)).color(palette.text_weak));
            }
            let response = ui.add(button).on_hover_ui(|ui| tooltip(ui, spec, shortcut));
            if response.clicked() {
                let ctx = ui.ctx().clone();
                shell.run(&ctx, spec);
                ui.close();
            }
        }
    });
}

/// The Select ▸ Selection Filters menu as a small floating window.
pub(super) fn selection_filter_window(
    shell: &mut Shell,
    ctx: &egui::Context,
    viewport: egui::Rect,
) {
    let mut open = true;
    egui::Window::new("Selection Filters")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(viewport.left_top() + Vec2::new(20.0, 20.0))
        .show(ctx, |ui| {
            let filter = shell.selection.user_filter_mut();
            ui.horizontal(|ui| {
                if ui.small_button("Select all").clicked() {
                    *filter = crate::selection::SelectionFilter::ALL;
                }
                if ui.small_button("Select none").clicked() {
                    *filter = crate::selection::SelectionFilter::NONE;
                }
            });
            ui.separator();
            for kind in EntityKind::ALL {
                let mut on = filter.allows(kind);
                let (_, plural) = kind.names();
                let mut label = plural.to_owned();
                if let Some(first) = label.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                if ui.checkbox(&mut on, label).changed() {
                    filter.set(kind, on);
                }
            }
        });
    if !open {
        shell.filter_menu_open = false;
    }
}
