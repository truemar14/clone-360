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
    /// Expression fields being edited, keyed by table and parameter name (a favorite is
    /// shown in two tables, and each copy needs its own field).
    buffers: HashMap<(String, String), ExprBuffer>,
    /// UI scale while its slider is dragged; applied on release so the slider does not
    /// move under the pointer as the zoom changes.
    ui_scale_drag: Option<f32>,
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

/// Text typed into a parameter's expression field.
#[derive(Debug, Clone)]
struct ExprBuffer {
    text: String,
    /// The expression the field started from. If the parameter changes underneath (undo,
    /// redo, the other copy of a favorite) the edit is dropped rather than applied.
    original: String,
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
    apply_param_edits(shell, ctx, edits);
    if let Some((name, expression)) = add {
        let checked = validate_new_parameter(&shell.design, &name, &expression);
        shell.dialogs.new_error = match checked {
            Ok(dimension) => {
                let unit = match dimension {
                    Dimension::Length => crate::design::model_unit(shell.design.units),
                    Dimension::Angle => c360_model::Unit::Degree,
                    Dimension::Scalar => c360_model::Unit::Unitless,
                };
                shell
                    .document
                    .add_user_parameter(&name, &expression, unit, "")
                    .err()
                    .map(|e| e.to_string())
            }
            Err(e) => Some(e),
        };
        shell.sync();
        if shell.dialogs.new_error.is_none() {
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

fn apply_param_edits(shell: &mut Shell, ctx: &egui::Context, edits: ParamEdits) {
    let find = |shell: &Shell, name: &str| {
        shell
            .design
            .parameters
            .iter()
            .find(|p| p.name == name)
            .map(|p| (p.id, p.favorite))
    };
    for (name, expression) in edits.expressions {
        if let Some((id, _)) = find(shell, &name) {
            shell.edit_document(ctx, |d| d.set_parameter_expression(id, &expression));
        }
    }
    if let Some(name) = edits.favorite
        && let Some((id, favorite)) = find(shell, &name)
    {
        shell.edit_document(ctx, |d| d.set_parameter_favorite(id, !favorite));
    }
    if let Some(name) = edits.delete
        && let Some((id, _)) = find(shell, &name)
    {
        shell.edit_document(ctx, |d| d.delete_parameter(id));
    }
}

/// Check a new user parameter's name and expression; returns the quantity it measures.
fn validate_new_parameter(
    design: &DesignView,
    name: &str,
    expression: &str,
) -> Result<Dimension, String> {
    let mut chars = name.chars();
    let valid_start = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_');
    if !valid_start || !chars.all(|c| c.is_alphanumeric() || c == '_') {
        return Err("Names start with a letter and use letters, digits and _".into());
    }
    if design.parameters.iter().any(|p| p.name == name) {
        return Err(format!("A parameter named {name} already exists"));
    }
    let lookup = |n: &str| design.parameter_value(n);
    let mut first_error = None;
    for dimension in [Dimension::Length, Dimension::Angle, Dimension::Scalar] {
        match units::evaluate(expression, dimension, design.units, &lookup) {
            Ok(_) => return Ok(dimension),
            Err(e) => {
                first_error.get_or_insert(e.to_string());
            }
        }
    }
    Err(first_error.unwrap_or_default())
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
    buffers: &mut HashMap<(String, String), ExprBuffer>,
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
                ui.label(match p.dimension {
                    Dimension::Length => design.units.symbol(),
                    Dimension::Angle => "deg",
                    Dimension::Scalar => "",
                });
                // Typing goes to a buffer and is applied when the field loses focus, so
                // each keystroke is not its own undo step.
                let key = (id.to_owned(), p.name.clone());
                let buffer = buffers.entry(key.clone()).or_insert_with(|| ExprBuffer {
                    text: p.expression.clone(),
                    original: p.expression.clone(),
                });
                let response = ui.add_sized(
                    [150.0, ui.spacing().interact_size.y],
                    egui::TextEdit::singleline(&mut buffer.text).id(expr_field_id(id, &p.name)),
                );
                if response.lost_focus() {
                    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    let stale = buffer.original != p.expression;
                    if !escape && !stale && buffer.text != buffer.original {
                        edits
                            .expressions
                            .push((p.name.clone(), buffer.text.clone()));
                    }
                    buffers.remove(&key);
                } else if !response.has_focus() && buffer.original != p.expression {
                    // The expression changed underneath an idle field.
                    buffers.remove(&key);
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

/// The expression field of parameter `name` in table `table`.
fn expr_field_id(table: &str, name: &str) -> egui::Id {
    egui::Id::unique(("param-expr", table, name))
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
                        let drag = &mut shell.dialogs.ui_scale_drag;
                        let mut zoom = drag.unwrap_or_else(|| ctx.zoom_factor());
                        let slider = egui::Slider::new(&mut zoom, UI_SCALE_RANGE)
                            .step_by(0.05)
                            .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                            .custom_parser(|text| {
                                let text = text.trim().trim_end_matches('%').trim();
                                text.parse::<f64>().ok().map(|v| v / 100.0)
                            });
                        // The rail is drawn with the inactive fill, which the theme leaves
                        // transparent for frameless toolbar buttons.
                        let response = ui
                            .scope(|ui| {
                                ui.spacing_mut().slider_width = 180.0;
                                ui.visuals_mut().widgets.inactive.bg_fill =
                                    Palette::current(ctx).border;
                                ui.add(slider)
                            })
                            .inner;
                        if response.dragged() {
                            *drag = Some(zoom);
                        } else {
                            if response.changed() || response.drag_stopped() {
                                ctx.set_zoom_factor(zoom);
                            }
                            *drag = None;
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

                    ui.label("Autosave");
                    ui.horizontal(|ui| {
                        let mut on = shell.autosave_minutes > 0;
                        if ui.checkbox(&mut on, "Every").changed() {
                            shell.autosave_minutes = if on {
                                crate::recovery::DEFAULT_MINUTES
                            } else {
                                0
                            };
                        }
                        ui.add_enabled_ui(on, |ui| {
                            let mut minutes = shell.autosave_minutes.max(1);
                            if ui
                                .add(
                                    egui::DragValue::new(&mut minutes)
                                        .range(1..=crate::recovery::MAX_MINUTES)
                                        .suffix(" min"),
                                )
                                .changed()
                                && on
                            {
                                shell.autosave_minutes = minutes;
                            }
                        });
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

    /// A shell whose document has the user parameters `width` and `thickness`.
    fn param_shell() -> Shell {
        let mut doc = c360_model::Document::new();
        let mm = c360_model::Unit::Millimeter;
        doc.add_user_parameter("width", "40 mm", mm, "").unwrap();
        doc.add_user_parameter("thickness", "4 mm", mm, "").unwrap();
        Shell::new(doc, "Params")
    }

    fn id(shell: &Shell, name: &str) -> c360_model::ParamId {
        shell
            .design
            .parameters
            .iter()
            .find(|p| p.name == name)
            .unwrap()
            .id
    }

    #[test]
    fn new_parameter_validation() {
        let d = param_shell().design;
        assert_eq!(
            validate_new_parameter(&d, "depth", "width / 4"),
            Ok(Dimension::Length)
        );
        assert_eq!(
            validate_new_parameter(&d, "tilt", "30 deg"),
            Ok(Dimension::Angle)
        );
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

    fn frame(shell: &mut Shell, ctx: &egui::Context, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            shell.show_panels(ui);
            let viewport = egui::CentralPanel::default().show(ui, |_| {}).response.rect;
            shell.show_overlays(ui.ctx(), viewport);
        });
        output.textures_delta.clear();
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn expression(shell: &Shell, name: &str) -> String {
        let p = shell.design.parameters.iter().find(|p| p.name == name);
        p.unwrap().expression.clone()
    }

    /// A shell with the Parameters dialog open and `table`/`name`'s field focused.
    fn focus_field(shell: &mut Shell, ctx: &egui::Context, table: &str, name: &str) {
        shell.dialogs.parameters = true;
        frame(shell, ctx, vec![]);
        ctx.memory_mut(|m| m.request_focus(expr_field_id(table, name)));
        frame(shell, ctx, vec![]);
        assert!(ctx.text_edit_focused());
    }

    #[test]
    fn typing_in_a_favorite_edits_once() {
        let ctx = egui::Context::default();
        let mut shell = param_shell();
        let thickness = id(&shell, "thickness");
        shell.edit_document(&ctx, |d| d.set_parameter_favorite(thickness, true));
        for table in ["favorites", "user"] {
            focus_field(&mut shell, &ctx, table, "thickness");
            frame(
                &mut shell,
                &ctx,
                vec![key(egui::Key::Home), egui::Event::Text("1".into())],
            );
            frame(&mut shell, &ctx, vec![key(egui::Key::Enter)]);
            frame(&mut shell, &ctx, vec![]);
        }
        assert_eq!(expression(&shell, "thickness"), "114 mm");
    }

    #[test]
    fn escape_discards_the_edit() {
        let ctx = egui::Context::default();
        let mut shell = param_shell();
        let undo = shell.document.history().undo_label().map(str::to_owned);
        focus_field(&mut shell, &ctx, "user", "width");
        frame(&mut shell, &ctx, vec![egui::Event::Text("5".into())]);
        frame(&mut shell, &ctx, vec![key(egui::Key::Escape)]);
        frame(&mut shell, &ctx, vec![]);
        assert_eq!(expression(&shell, "width"), "40 mm");
        assert_eq!(
            shell.document.history().undo_label().map(str::to_owned),
            undo
        );
    }

    #[test]
    fn escape_in_a_field_keeps_the_running_command() {
        let ctx = egui::Context::default();
        let mut shell = param_shell();
        shell.run_id(&ctx, "fillet");
        focus_field(&mut shell, &ctx, "user", "width");
        frame(&mut shell, &ctx, vec![key(egui::Key::Escape)]);
        assert!(shell.active_command().is_some());
        frame(&mut shell, &ctx, vec![key(egui::Key::Escape)]);
        assert!(shell.active_command().is_none(), "a second Esc cancels");
    }

    #[test]
    fn undo_while_a_field_is_focused_is_not_reverted() {
        let ctx = egui::Context::default();
        let mut shell = param_shell();
        let width = id(&shell, "width");
        shell.edit_document(&ctx, |d| d.set_parameter_expression(width, "50 mm"));
        focus_field(&mut shell, &ctx, "user", "width");
        shell.run_action(&ctx, crate::command::Action::Undo);
        ctx.memory_mut(|m| m.surrender_focus(expr_field_id("user", "width")));
        frame(&mut shell, &ctx, vec![]);
        frame(&mut shell, &ctx, vec![]);
        assert_eq!(expression(&shell, "width"), "40 mm");
        assert!(
            shell.document.history().redo_label().is_some(),
            "redo survives"
        );
    }

    #[test]
    fn favorites_are_undoable() {
        let ctx = egui::Context::default();
        let mut shell = param_shell();
        let edits = ParamEdits {
            favorite: Some("width".into()),
            ..Default::default()
        };
        apply_param_edits(&mut shell, &ctx, edits);
        assert!(shell.design.parameters[0].favorite);
        shell.run_action(&ctx, crate::command::Action::Undo);
        assert!(!shell.design.parameters[0].favorite);
    }
}
