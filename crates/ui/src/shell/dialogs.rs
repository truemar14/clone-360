//! Modeless dialogs: Parameters, Preferences and the keyboard shortcut reference.

use std::collections::HashMap;

use egui::{RichText, Vec2};

use super::Shell;
use crate::command::keymap::format_shortcut;
use crate::command::registry;
use crate::design::{DesignView, Parameter, ParameterSource};
use crate::icons;
use crate::prefs::{self, UI_SCALE_RANGE};
use crate::theme::{self, Palette, ThemeChoice};
use crate::units::{self, Dimension, LengthUnit};

/// Which dialogs are open, plus their edit buffers.
#[derive(Debug, Default)]
pub(super) struct DialogState {
    pub(super) parameters: bool,
    pub(super) preferences: bool,
    pub(super) shortcuts: bool,
    /// Expression text being edited, per parameter name.
    buffers: HashMap<String, String>,
    new_name: String,
    new_expression: String,
    new_error: Option<String>,
}

pub(super) fn show(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    if shell.dialogs.parameters {
        parameters(shell, ctx, viewport);
    }
    if shell.dialogs.preferences {
        preferences(shell, ctx, viewport);
    }
    if shell.dialogs.shortcuts {
        shortcuts(shell, ctx, viewport);
    }
}

/// What the parameter table asked for this frame.
#[derive(Debug, Default)]
struct ParamEdits {
    expressions: Vec<(String, String)>,
    delete: Option<String>,
    favorite: Option<String>,
}

fn parameters(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    let mut open = true;
    let palette = Palette::current(ctx);
    let mut edits = ParamEdits::default();
    let mut add = None;
    egui::Window::new("Parameters")
        .open(&mut open)
        .default_pos(viewport.left_top() + Vec2::new(40.0, 40.0))
        .default_size([660.0, 440.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, palette.border);
            let design = &shell.design;
            let buffers = &mut shell.dialogs.buffers;
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    let params = &design.parameters;
                    let favorites: Vec<_> = params.iter().filter(|p| p.favorite).collect();
                    if !favorites.is_empty() {
                        ui.strong(format!("{} Favorites", icons::STAR));
                        table(
                            ui,
                            "favorites",
                            &favorites,
                            design,
                            buffers,
                            &mut edits,
                            palette,
                        );
                        ui.add_space(8.0);
                    }
                    let user: Vec<_> = params
                        .iter()
                        .filter(|p| p.source == ParameterSource::User)
                        .collect();
                    ui.strong("User Parameters");
                    table(ui, "user", &user, design, buffers, &mut edits, palette);
                    add = add_row(
                        ui,
                        &mut shell.dialogs.new_name,
                        &mut shell.dialogs.new_expression,
                    );
                    if let Some(error) = &shell.dialogs.new_error {
                        ui.colored_label(palette.error, error);
                    }
                    ui.add_space(8.0);
                    ui.strong("Model Parameters");
                    let mut features: Vec<&str> = Vec::new();
                    for p in params.iter().filter(|p| p.source == ParameterSource::Model) {
                        if let Some(f) = p.feature.as_deref()
                            && !features.contains(&f)
                        {
                            features.push(f);
                        }
                    }
                    for feature in features {
                        let rows: Vec<_> = params
                            .iter()
                            .filter(|p| p.feature.as_deref() == Some(feature))
                            .collect();
                        egui::CollapsingHeader::new(feature)
                            .id_salt(("params", feature))
                            .default_open(true)
                            .show(ui, |ui| {
                                table(ui, feature, &rows, design, buffers, &mut edits, palette);
                            });
                    }
                });
        });
    apply_param_edits(shell, edits);
    if let Some((name, expression)) = add {
        shell.dialogs.new_error = validate_new_parameter(&shell.design, &name, &expression).err();
        if shell.dialogs.new_error.is_none() {
            shell.edit("Add Parameter", |d| {
                d.add_user_parameter(&name, &expression, "")
            });
            shell.dialogs.new_name.clear();
            shell.dialogs.new_expression.clear();
        }
    }
    if !open {
        shell.dialogs.parameters = false;
        shell.dialogs.buffers.clear();
        shell.dialogs.new_error = None;
    }
}

fn apply_param_edits(shell: &mut Shell, edits: ParamEdits) {
    for (name, expression) in edits.expressions {
        shell.dialogs.buffers.remove(&name);
        shell.edit("Change Parameter", |d| {
            if let Some(p) = d.parameters.iter_mut().find(|p| p.name == name) {
                p.expression = expression;
            }
            d.recompute_parameters();
        });
    }
    if let Some(name) = edits.favorite
        && let Some(p) = shell.design.parameters.iter_mut().find(|p| p.name == name)
    {
        p.favorite = !p.favorite;
    }
    if let Some(name) = edits.delete {
        shell.edit("Delete Parameter", |d| {
            d.parameters.retain(|p| p.name != name);
            d.recompute_parameters();
        });
    }
}

/// Check a new user parameter's name and expression.
fn validate_new_parameter(design: &DesignView, name: &str, expression: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let valid_start = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_');
    if !valid_start || !chars.all(|c| c.is_alphanumeric() || c == '_') {
        return Err("Names start with a letter and use letters, digits and _".into());
    }
    if design.parameters.iter().any(|p| p.name == name) {
        return Err(format!("A parameter named {name} already exists"));
    }
    let lookup = |n: &str| design.parameter_value(n);
    units::evaluate(expression, Dimension::Length, design.units, &lookup)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn add_row(
    ui: &mut egui::Ui,
    name: &mut String,
    expression: &mut String,
) -> Option<(String, String)> {
    let mut add = None;
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(name)
                .hint_text("name")
                .desired_width(110.0),
        );
        ui.label("=");
        let expr = ui.add(
            egui::TextEdit::singleline(expression)
                .hint_text("expression, e.g. 12 mm")
                .desired_width(160.0),
        );
        let enter = expr.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button(format!("{} Add", icons::PLUS)).clicked() || enter {
            add = Some((name.trim().to_owned(), expression.trim().to_owned()));
        }
    });
    add
}

fn table(
    ui: &mut egui::Ui,
    id: &str,
    rows: &[&Parameter],
    design: &DesignView,
    buffers: &mut HashMap<String, String>,
    edits: &mut ParamEdits,
    palette: &Palette,
) {
    egui::Grid::new(("param-grid", id))
        .num_columns(6)
        .striped(true)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            for label in ["", "Name", "Unit", "Expression", "Value", "Comments"] {
                ui.label(RichText::new(label).small().color(palette.text_weak));
            }
            ui.end_row();
            for p in rows {
                let color = if p.favorite {
                    palette.warning
                } else {
                    palette.disabled
                };
                if ui
                    .add(egui::Button::new(RichText::new(icons::STAR).color(color)).frame(false))
                    .on_hover_text("Favorite")
                    .clicked()
                {
                    edits.favorite = Some(p.name.clone());
                }
                ui.label(&p.name);
                ui.label(design.units.symbol());
                // Typing goes to a buffer and is applied when the field loses focus, so
                // each keystroke is not its own undo step.
                let buffer = buffers
                    .entry(p.name.clone())
                    .or_insert_with(|| p.expression.clone());
                let response = ui.add_sized(
                    [150.0, ui.spacing().interact_size.y],
                    egui::TextEdit::singleline(buffer).id_salt(("param-expr", &p.name)),
                );
                if response.lost_focus() && *buffer != p.expression {
                    edits.expressions.push((p.name.clone(), buffer.clone()));
                } else if !response.has_focus() && *buffer != p.expression {
                    // Undo/redo changed the expression underneath an idle buffer.
                    *buffer = p.expression.clone();
                }
                match &p.value {
                    Ok(v) => {
                        ui.label(units::format_value(*v, p.dimension, design.units));
                    }
                    Err(e) => {
                        ui.colored_label(palette.error, format!("{} {e}", icons::WARNING));
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&p.comment).color(palette.text_weak));
                    let deletable = p.source == ParameterSource::User;
                    if deletable
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new(icons::TRASH).color(palette.text_weak),
                                )
                                .frame(false),
                            )
                            .on_hover_text("Delete parameter")
                            .clicked()
                    {
                        edits.delete = Some(p.name.clone());
                    }
                });
                ui.end_row();
            }
        });
}

fn preferences(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    let mut open = true;
    egui::Window::new("Preferences")
        .open(&mut open)
        .default_pos(viewport.center() - Vec2::new(200.0, 160.0))
        .default_width(400.0)
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.set_min_width(420.0);
            // Framed inputs inside dialogs; the toolbar keeps frameless buttons.
            ui.visuals_mut().widgets.inactive.bg_stroke =
                egui::Stroke::new(1.0, Palette::current(ctx).border);
            egui::Grid::new("prefs-grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Theme");
                    ui.horizontal(|ui| {
                        for choice in ThemeChoice::ALL {
                            if ui
                                .radio_value(&mut shell.theme, choice, choice.label())
                                .changed()
                            {
                                theme::set_choice(ctx, choice);
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("UI scale");
                    ui.horizontal(|ui| {
                        let mut zoom = ctx.zoom_factor();
                        let slider = egui::Slider::new(&mut zoom, UI_SCALE_RANGE)
                            .step_by(0.05)
                            .custom_formatter(|v, _| format!("{:.0}%", v * 100.0));
                        // The rail is drawn with the inactive fill, which the theme leaves
                        // transparent for frameless toolbar buttons.
                        let changed = ui
                            .scope(|ui| {
                                ui.spacing_mut().slider_width = 180.0;
                                ui.visuals_mut().widgets.inactive.bg_fill =
                                    Palette::current(ctx).border;
                                ui.add(slider).changed()
                            })
                            .inner;
                        if changed {
                            ctx.set_zoom_factor(zoom);
                        }
                        if ui.small_button("Reset").clicked() {
                            ctx.set_zoom_factor(1.0);
                        }
                    });
                    ui.end_row();

                    ui.label("Default units");
                    egui::ComboBox::from_id_salt("prefs-units")
                        .selected_text(shell.default_units.symbol())
                        .show_ui(ui, |ui| {
                            for unit in LengthUnit::ALL {
                                ui.selectable_value(&mut shell.default_units, unit, unit.symbol());
                            }
                        });
                    ui.end_row();

                    ui.label("Panels");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut shell.panels.browser, "Browser");
                        ui.checkbox(&mut shell.panels.timeline, "Timeline");
                        ui.checkbox(&mut shell.panels.comments, "Comments");
                        ui.checkbox(&mut shell.panels.data, "Data Panel");
                    });
                    ui.end_row();
                });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Restore Defaults").clicked() {
                    let defaults = prefs::Preferences {
                        recent_commands: shell.recent.clone(),
                        ..Default::default()
                    };
                    shell.apply_preferences(ctx, &defaults);
                }
                ui.weak("Units apply to new designs.");
            });
            match prefs::default_path() {
                Some(path) => ui.weak(format!("Saved to {}", path.display())),
                None => ui.weak("No configuration directory: preferences are not saved."),
            };
        });
    if !open {
        shell.dialogs.preferences = false;
        shell.save_preferences(ctx);
    }
}

fn shortcuts(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    let mut open = true;
    egui::Window::new("Keyboard Shortcuts")
        .open(&mut open)
        .default_pos(viewport.right_top() + Vec2::new(-380.0, 16.0))
        .resizable(false)
        .show(ctx, |ui| {
            let palette = Palette::current(ctx);
            egui::ScrollArea::vertical()
                .min_scrolled_height((viewport.height() - 120.0).max(200.0))
                .show(ui, |ui| {
                    egui::Grid::new("shortcuts-grid")
                        .num_columns(2)
                        .spacing([32.0, 4.0])
                        .show(ui, |ui| {
                            let mut rows: Vec<_> = shell
                                .keymap
                                .bindings()
                                .iter()
                                .map(|(shortcut, id)| {
                                    let spec = registry::find(id);
                                    (spec.map_or("General", shortcut_section), shortcut, id, spec)
                                })
                                .collect();
                            let order = ["Sketch", "Model", "General"];
                            rows.sort_by_key(|r| order.iter().position(|s| *s == r.0));
                            let mut section = "";
                            for (this, shortcut, id, spec) in rows {
                                if this != section {
                                    section = this;
                                    ui.label(
                                        RichText::new(section).strong().color(palette.text_weak),
                                    );
                                    ui.end_row();
                                }
                                ui.label(spec.map_or(*id, |c| c.name));
                                ui.monospace(format_shortcut(shortcut));
                                ui.end_row();
                            }
                            ui.label(RichText::new("Dialogs").strong().color(palette.text_weak));
                            ui.end_row();
                            for (name, keys) in [
                                ("OK", "Enter"),
                                ("Cancel", "Esc"),
                                ("UI zoom in / out / reset", "Ctrl + / Ctrl - / Ctrl 0"),
                            ] {
                                ui.label(name);
                                ui.monospace(keys);
                                ui.end_row();
                            }
                        });
                });
        });
    if !open {
        shell.dialogs.shortcuts = false;
    }
}

/// Heading a command's shortcut is listed under.
fn shortcut_section(spec: &crate::command::CommandSpec) -> &'static str {
    use crate::command::RibbonTab;
    if spec.tabs.is_empty() {
        "General"
    } else if spec.tabs.iter().all(|t| *t == RibbonTab::Sketch) {
        "Sketch"
    } else {
        "Model"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_parameter_validation() {
        let d = DesignView::sample();
        assert!(validate_new_parameter(&d, "depth", "width / 4").is_ok());
        assert!(validate_new_parameter(&d, "2depth", "1").is_err());
        assert!(validate_new_parameter(&d, "de pth", "1").is_err());
        assert!(
            validate_new_parameter(&d, "width", "1")
                .unwrap_err()
                .contains("exists")
        );
        assert!(
            validate_new_parameter(&d, "depth", "nope")
                .unwrap_err()
                .contains("nope")
        );
    }
}
