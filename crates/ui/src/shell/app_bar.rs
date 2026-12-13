//! The application bar: data panel toggle, file menu, quick actions and the document tab.

use egui::{Align, Layout, RichText};

use super::Shell;
use super::widgets::{icon_button, toggle_icon};
use crate::command::Action;
use crate::icons;
use crate::theme::{self, Palette, ThemeChoice};

pub(super) fn show(shell: &mut Shell, ui: &mut egui::Ui) {
    let palette = Palette::current(ui.ctx());
    egui::Panel::top("app_bar")
        .exact_size(30.0)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(palette.app_bar)
                .inner_margin(egui::Margin::symmetric(6, 2)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                left(shell, ui, palette);
                ui.separator();
                document_tab(shell, ui, palette);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    right(shell, ui, palette);
                });
            });
        });
}

fn left(shell: &mut Shell, ui: &mut egui::Ui, palette: &Palette) {
    toggle_icon(
        ui,
        &mut shell.panels.data,
        icons::SQUARES_FOUR,
        "Show Data Panel",
    );
    ui.menu_button(
        RichText::new(format!("{} {}", icons::FILE, icons::CARET_DOWN)).size(14.0),
        |ui| file_menu(shell, ui),
    )
    .response
    .on_hover_text("File");
    let ctx = ui.ctx().clone();
    if icon_button(ui, icons::FLOPPY_DISK, 15.0, palette.text, "Save (Ctrl+S)").clicked() {
        shell.run_action(&ctx, Action::Save);
    }
    let undo_tip = match shell.document.history().undo_label() {
        Some(label) => format!("Undo {label} (Ctrl+Z)"),
        None => "Undo (Ctrl+Z)".to_owned(),
    };
    let can_undo = shell.document.history().undo_label().is_some();
    let can_redo = shell.document.history().redo_label().is_some();
    if ui
        .add_enabled_ui(can_undo, |ui| {
            icon_button(
                ui,
                icons::ARROW_COUNTER_CLOCKWISE,
                15.0,
                palette.text,
                &undo_tip,
            )
        })
        .inner
        .clicked()
    {
        shell.run_action(&ctx, Action::Undo);
    }
    if ui
        .add_enabled_ui(can_redo, |ui| {
            icon_button(
                ui,
                icons::ARROW_CLOCKWISE,
                15.0,
                palette.text,
                "Redo (Ctrl+Y)",
            )
        })
        .inner
        .clicked()
    {
        shell.run_action(&ctx, Action::Redo);
    }
}

fn file_menu(shell: &mut Shell, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let keymap = shell.keymap.clone();
    let item = |ui: &mut egui::Ui, icon: &str, label: &str, command: &str| {
        let shortcut = keymap
            .shortcut_for(command)
            .map(|s| ctx.format_shortcut(&s))
            .unwrap_or_default();
        ui.add(egui::Button::new(format!("{icon}  {label}")).shortcut_text(shortcut))
            .clicked()
    };
    if item(ui, icons::FILE, "New Design", "new_design") {
        shell.run_action(&ctx, Action::New);
    }
    if item(ui, icons::FOLDER_OPEN, "Open…", "open") {
        shell.run_action(&ctx, Action::Open);
    }
    ui.separator();
    if item(ui, icons::FLOPPY_DISK, "Save", "save") {
        shell.run_action(&ctx, Action::Save);
    }
    if item(ui, icons::FLOPPY_DISK, "Save As…", "save_as") {
        shell.run_action(&ctx, Action::SaveAs);
    }
    if item(ui, icons::DOWNLOAD_SIMPLE, "Import STEP…", "import_step") {
        shell.run_action(&ctx, Action::ImportStep);
    }
    if item(ui, icons::EXPORT, "Export…", "export") {
        shell.run_action(&ctx, Action::Export);
    }
    ui.separator();
    ui.menu_button(format!("{}  View", icons::MONITOR), |ui| {
        ui.checkbox(&mut shell.panels.browser, "Browser");
        ui.checkbox(&mut shell.panels.timeline, "Timeline");
        ui.checkbox(&mut shell.panels.comments, "Comments");
        ui.checkbox(&mut shell.panels.data, "Data Panel");
    });
    if ui.button(format!("{}  Preferences", icons::GEAR)).clicked() {
        shell.run_action(&ctx, Action::Preferences);
    }
    ui.separator();
    if ui.button(format!("{}  Exit", icons::X)).clicked() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn document_tab(shell: &mut Shell, ui: &mut egui::Ui, palette: &Palette) {
    egui::Frame::new()
        .fill(palette.toolbar)
        .stroke(egui::Stroke::new(1.0, palette.border))
        .corner_radius(egui::CornerRadius {
            nw: 4,
            ne: 4,
            sw: 0,
            se: 0,
        })
        .inner_margin(egui::Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::CUBE).color(palette.accent));
                ui.label(RichText::new(&shell.design.name).strong());
                if shell.unsaved {
                    ui.label(RichText::new("•").color(palette.text_weak))
                        .on_hover_text("Unsaved changes");
                }
            });
        });
    let ctx = ui.ctx().clone();
    if icon_button(ui, icons::PLUS, 13.0, palette.text_weak, "New Design").clicked() {
        shell.notify(&ctx, "Multiple documents are not supported yet");
    }
}

fn right(shell: &mut Shell, ui: &mut egui::Ui, palette: &Palette) {
    let ctx = ui.ctx().clone();
    ui.label(
        RichText::new(icons::USER_CIRCLE)
            .size(18.0)
            .color(palette.text_weak),
    )
    .on_hover_text("Signed out: Clone 360 needs no account");
    ui.menu_button(RichText::new(icons::QUESTION).size(16.0), |ui| {
        if ui
            .button(format!("{}  Keyboard Shortcuts", icons::KEYBOARD))
            .clicked()
        {
            shell.run_action(&ctx, Action::Shortcuts);
        }
        ui.hyperlink_to("Project on GitHub", crate::diagnostics::REPOSITORY);
        ui.separator();
        if ui
            .button(format!("{}  About Clone 360", icons::INFO))
            .clicked()
        {
            shell.run_action(&ctx, Action::About);
        }
    });
    ui.label(
        RichText::new(icons::BELL)
            .size(16.0)
            .color(palette.text_weak),
    )
    .on_hover_text("No notifications");
    let dark = ctx.theme() == egui::Theme::Dark;
    let (icon, tip, next) = if dark {
        (icons::SUN, "Switch to light theme", ThemeChoice::Light)
    } else {
        (icons::MOON, "Switch to dark theme", ThemeChoice::Dark)
    };
    if icon_button(ui, icon, 15.0, palette.text, tip).clicked() {
        shell.theme = next;
        theme::set_choice(&ctx, next);
    }
    if icon_button(
        ui,
        icons::MAGNIFYING_GLASS,
        15.0,
        palette.text,
        "Search commands (S)",
    )
    .clicked()
    {
        shell.run_action(&ctx, Action::CommandPalette);
    }
}
