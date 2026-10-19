//! The command palette (Fusion's "S" shortcut box): type to fuzzy-search every command.

use egui::text::LayoutJob;
use egui::{Key, Modifiers, RichText, TextFormat, Vec2};

use super::Shell;
use crate::command::fuzzy::{Ranked, rank_commands};
use crate::command::keymap::format_shortcut;
use crate::command::registry;
use crate::icons;
use crate::theme::Palette;

const MAX_RESULTS: usize = 12;
const WIDTH: f32 = 380.0;

#[derive(Debug, Default)]
pub(super) struct PaletteState {
    pub(super) open: bool,
    query: String,
    selected: usize,
    focus: bool,
}

impl PaletteState {
    pub(super) fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
        self.focus = true;
    }
}

pub(super) fn show(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    if !shell.palette.open {
        return;
    }
    let palette = Palette::current(ctx);
    let results: Vec<Ranked> = rank_commands(&shell.palette.query, registry::all(), &shell.recent)
        .into_iter()
        .take(MAX_RESULTS)
        .collect();
    let state = &mut shell.palette;
    state.selected = state.selected.min(results.len().saturating_sub(1));
    // Arrow keys move the highlight; take them before the text field sees them.
    ctx.input_mut(|i| {
        if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
            state.selected = (state.selected + 1).min(results.len().saturating_sub(1));
        }
        if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
            state.selected = state.selected.saturating_sub(1);
        }
    });
    let mut run = None;
    let mut lost_focus = false;
    let area = egui::Area::new(egui::Id::unique("command_palette"))
        .fixed_pos(viewport.center_top() + Vec2::new(0.0, 40.0))
        .pivot(egui::Align2::CENTER_TOP)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(WIDTH);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icons::MAGNIFYING_GLASS).color(palette.text_weak));
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut state.query)
                                .hint_text("Search commands")
                                .desired_width(f32::INFINITY)
                                .id_salt("palette-query"),
                        );
                        if state.focus {
                            edit.request_focus();
                            state.focus = false;
                        }
                        if edit.changed() {
                            state.selected = 0;
                        }
                        lost_focus = edit.lost_focus();
                    });
                    if results.is_empty() {
                        ui.weak("No matching commands");
                        return;
                    }
                    ui.separator();
                    for (i, result) in results.iter().enumerate() {
                        let response =
                            result_row(ui, result, i == state.selected, &shell.keymap, palette);
                        if response.clicked() {
                            run = Some(result.spec);
                        }
                        if response.hovered() {
                            state.selected = i;
                        }
                    }
                });
        });
    if lost_focus && run.is_none() {
        let (enter, escape) =
            ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        if enter {
            run = results.get(shell.palette.selected).map(|r| r.spec);
        } else if !escape && area.response.contains_pointer() {
            // Pressing on a result row takes focus from the field before the click lands;
            // keep the palette open so the click can run the command.
            shell.palette.focus = true;
        } else {
            shell.palette.open = false;
        }
    }
    if let Some(spec) = run {
        shell.palette.open = false;
        shell.run(ctx, spec);
    }
}

fn result_row(
    ui: &mut egui::Ui,
    result: &Ranked,
    selected: bool,
    keymap: &crate::command::Keymap,
    palette: &Palette,
) -> egui::Response {
    let spec = result.spec;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut name = LayoutJob::default();
    for (i, c) in spec.name.chars().enumerate() {
        let matched = result.indices.contains(&i);
        name.append(
            c.encode_utf8(&mut [0; 4]),
            0.0,
            TextFormat {
                font_id: font.clone(),
                color: if matched {
                    palette.accent
                } else {
                    palette.text
                },
                ..Default::default()
            },
        );
    }
    let shortcut = keymap
        .shortcut_for(spec.id)
        .map(|s| format_shortcut(&s))
        .unwrap_or_default();
    let right = if spec.tabs.is_empty() {
        shortcut
    } else {
        format!("{}   {shortcut}", spec.path())
    };
    let button = egui::Button::new((RichText::new(spec.icon).color(palette.accent), name))
        .right_text(RichText::new(right).small().color(palette.text_weak))
        .frame_when_inactive(selected)
        .selected(selected)
        .min_size(Vec2::new(WIDTH, 22.0));
    ui.add(button)
}
