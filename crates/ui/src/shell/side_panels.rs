//! The Data panel (project files, left) and the Comments panel (right), plus the small
//! tabs that reopen collapsed panels.

use egui::{RichText, Vec2};

use super::Shell;
use super::widgets::panel_header;
use crate::icons;
use crate::theme::Palette;

/// A comment in the Comments panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Comment {
    author: String,
    text: String,
}

#[derive(Debug)]
pub(super) struct SidePanelState {
    comments: Vec<Comment>,
    draft: String,
    project: usize,
}

impl Default for SidePanelState {
    fn default() -> Self {
        Self {
            comments: vec![Comment {
                author: "Clone 360".into(),
                text: "Comments are stored locally until collaboration lands.".into(),
            }],
            draft: String::new(),
            project: 0,
        }
    }
}

const PROJECTS: [&str; 3] = ["My Designs", "Shop Fixtures", "Samples"];
const FILES: [(&str, &str, &str); 5] = [
    ("Bracket v3", "Edited just now", icons::CUBE),
    ("Gearbox v2", "Edited yesterday", icons::CUBE),
    ("M6 Bolt", "Edited 3 days ago", icons::CUBE),
    ("Housing v7", "Edited last week", icons::CUBE),
    ("Fixtures", "Folder", icons::FOLDER_SIMPLE),
];

pub(super) fn data_panel(shell: &mut Shell, ui: &mut egui::Ui) {
    let palette = Palette::current(ui.ctx());
    egui::Panel::left("data_panel")
        .default_size(230.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(palette.panel))
        .show(ui, |ui| {
            if panel_header(ui, "DATA PANEL", Some(icons::X)) {
                shell.panels.data = false;
            }
            egui::Frame::new()
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    let state = &mut shell.side;
                    egui::ComboBox::from_id_salt("data-project")
                        .width(ui.available_width())
                        .selected_text(PROJECTS[state.project])
                        .show_index(ui, &mut state.project, PROJECTS.len(), |i| PROJECTS[i]);
                    ui.horizontal(|ui| {
                        let _ = ui.button(format!("{} Upload", icons::DOWNLOAD_SIMPLE));
                        let _ = ui.button(format!("{} New Folder", icons::FOLDER_SIMPLE));
                    });
                    ui.separator();
                    for (name, detail, icon) in FILES {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon).size(26.0).color(palette.accent));
                            ui.vertical(|ui| {
                                ui.strong(name);
                                ui.small(detail);
                            });
                        });
                        ui.add_space(4.0);
                    }
                    ui.add_space(8.0);
                    ui.weak("Local projects only: cloud data is not part of Clone 360.");
                });
        });
}

pub(super) fn comments_panel(shell: &mut Shell, ui: &mut egui::Ui) {
    let palette = Palette::current(ui.ctx());
    egui::Panel::right("comments")
        .default_size(240.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(palette.panel))
        .show(ui, |ui| {
            if panel_header(ui, "COMMENTS", Some(icons::CARET_RIGHT)) {
                shell.panels.comments = false;
            }
            egui::Frame::new()
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    let state = &mut shell.side;
                    for comment in &state.comments {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(icons::USER_CIRCLE)
                                    .size(18.0)
                                    .color(palette.accent),
                            );
                            ui.strong(&comment.author);
                        });
                        ui.label(&comment.text);
                        ui.add_space(6.0);
                    }
                    ui.separator();
                    ui.add(
                        egui::TextEdit::multiline(&mut state.draft)
                            .hint_text("Add a comment")
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                    );
                    if ui
                        .add_enabled(!state.draft.trim().is_empty(), egui::Button::new("Post"))
                        .clicked()
                    {
                        state.comments.push(Comment {
                            author: "You".into(),
                            text: std::mem::take(&mut state.draft).trim().to_owned(),
                        });
                    }
                });
        });
}

/// Which collapsed panel a tab reopens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Browser,
    Comments,
}

pub(super) fn collapsed_tab(
    shell: &mut Shell,
    ctx: &egui::Context,
    viewport: egui::Rect,
    side: Side,
) {
    let palette = Palette::current(ctx);
    let (id, pos, pivot, label) = match side {
        Side::Browser => (
            "browser_tab",
            viewport.left_top() + Vec2::new(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            format!("BROWSER {}", icons::CARET_RIGHT),
        ),
        Side::Comments => (
            "comments_tab",
            viewport.right_bottom() - Vec2::new(8.0, 8.0),
            egui::Align2::RIGHT_BOTTOM,
            format!("{} COMMENTS {}", icons::CHAT_CIRCLE_TEXT, icons::PLUS),
        ),
    };
    egui::Area::new(egui::Id::unique(id))
        .fixed_pos(pos)
        .pivot(pivot)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let button = egui::Button::new(
                RichText::new(label)
                    .small()
                    .strong()
                    .color(palette.text_weak),
            )
            .fill(palette.overlay)
            .stroke(egui::Stroke::new(1.0, palette.border));
            if ui.add(button).clicked() {
                match side {
                    Side::Browser => shell.panels.browser = true,
                    Side::Comments => shell.panels.comments = true,
                }
            }
        });
}
