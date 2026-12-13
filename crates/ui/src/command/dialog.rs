//! [`DialogCommand`]: a command driven by its spec's [`InputSpec`] list.

use egui::{Color32, RichText, Stroke};

use super::{Behavior, Command, CommandContext, CommandError, CommandSpec, InputKind, InputSpec};
use crate::design::DesignView;
use crate::icons;
use crate::selection::{EntityRef, PickMode};
use crate::theme::Palette;
use crate::units::{self, Dimension, ExprError};

/// Runtime state of one dialog field.
#[derive(Debug, Clone, PartialEq)]
enum FieldValue {
    Selection {
        picked: Vec<EntityRef>,
        /// When editing a feature, its stored references count as satisfied until the
        /// user picks something new.
        keep_existing: Option<String>,
    },
    Value {
        text: String,
    },
    Choice(usize),
    Toggle(bool),
    Text(String),
}

#[derive(Debug, Clone)]
struct Field {
    spec: InputSpec,
    value: FieldValue,
}

impl Field {
    fn new(spec: InputSpec) -> Self {
        let value = match spec.kind {
            InputKind::Selection { .. } => FieldValue::Selection {
                picked: Vec::new(),
                keep_existing: None,
            },
            InputKind::Value { default, .. } => FieldValue::Value {
                text: default.to_owned(),
            },
            InputKind::Choice { default, .. } => FieldValue::Choice(default),
            InputKind::Toggle { default } => FieldValue::Toggle(default),
            InputKind::Text { default } => FieldValue::Text(default.to_owned()),
        };
        Self { spec, value }
    }

    fn evaluate(&self, design: &DesignView) -> Option<Result<f64, ExprError>> {
        match (&self.value, self.spec.kind) {
            (FieldValue::Value { text }, InputKind::Value { dimension, .. }) => {
                let lookup = |name: &str| design.parameter_value(name);
                Some(units::evaluate(text, dimension, design.units, &lookup))
            }
            _ => None,
        }
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        match (&self.value, self.spec.kind) {
            (
                FieldValue::Selection {
                    picked,
                    keep_existing,
                },
                InputKind::Selection { min, .. },
            ) => {
                if picked.len() < min && keep_existing.is_none() {
                    return Err(CommandError::NeedsSelection {
                        field: self.spec.label.to_owned(),
                        min,
                    });
                }
                Ok(())
            }
            _ => match self.evaluate(design) {
                Some(Err(e)) => Err(CommandError::InvalidValue {
                    field: self.spec.label.to_owned(),
                    message: e.to_string(),
                }),
                _ => Ok(()),
            },
        }
    }
}

/// A command whose dialog is generated from [`InputSpec`]s.
#[derive(Debug)]
pub struct DialogCommand {
    spec: &'static CommandSpec,
    fields: Vec<Field>,
    /// Index of the selection field receiving picks.
    active: Option<usize>,
}

impl DialogCommand {
    /// A fresh command with default inputs.
    pub fn new(spec: &'static CommandSpec) -> Self {
        let inputs: &[InputSpec] = match spec.behavior {
            Behavior::Dialog { inputs, .. } | Behavior::Sketch { inputs } => inputs,
            Behavior::Action(_) => &[],
        };
        Self {
            spec,
            fields: inputs.iter().copied().map(Field::new).collect(),
            active: None,
        }
    }

    /// The picks of selection field `index`.
    pub fn picked(&self, index: usize) -> &[EntityRef] {
        match self.fields.get(index).map(|f| &f.value) {
            Some(FieldValue::Selection { picked, .. }) => picked,
            _ => &[],
        }
    }

    /// The text of value or text field `index`.
    pub fn text(&self, index: usize) -> &str {
        match self.fields.get(index).map(|f| &f.value) {
            Some(FieldValue::Value { text } | FieldValue::Text(text)) => text,
            _ => "",
        }
    }

    /// The value of value field `index` in base units (mm, radians), if it evaluates.
    pub fn value(&self, index: usize, design: &DesignView) -> Option<f64> {
        self.fields.get(index)?.evaluate(design)?.ok()
    }

    /// The option chosen in drop-down `index`.
    pub fn choice(&self, index: usize) -> usize {
        match self.fields.get(index).map(|f| &f.value) {
            Some(FieldValue::Choice(c)) => *c,
            _ => 0,
        }
    }

    /// The state of check box `index`.
    pub fn toggle(&self, index: usize) -> bool {
        matches!(
            self.fields.get(index).map(|f| &f.value),
            Some(FieldValue::Toggle(true))
        )
    }

    /// Prefill selection field `index` (editing a feature). `existing` describes stored
    /// references that could not be shown as picks; they count as a valid input.
    pub fn set_picked(&mut self, index: usize, picks: Vec<EntityRef>, existing: Option<String>) {
        if let Some(Field {
            value:
                FieldValue::Selection {
                    picked,
                    keep_existing,
                },
            ..
        }) = self.fields.get_mut(index)
        {
            *picked = picks;
            *keep_existing = existing;
        }
    }

    /// Prefill value or text field `index`.
    pub fn set_text(&mut self, index: usize, value: &str) {
        if let Some(Field {
            value: FieldValue::Value { text } | FieldValue::Text(text),
            ..
        }) = self.fields.get_mut(index)
        {
            *text = value.to_owned();
        }
    }

    /// Prefill drop-down `index`.
    pub fn set_choice(&mut self, index: usize, value: usize) {
        if let Some(Field {
            value: FieldValue::Choice(c),
            ..
        }) = self.fields.get_mut(index)
        {
            *c = value;
        }
    }

    /// Prefill check box `index`.
    pub fn set_toggle(&mut self, index: usize, value: bool) {
        if let Some(Field {
            value: FieldValue::Toggle(t),
            ..
        }) = self.fields.get_mut(index)
        {
            *t = value;
        }
    }

    /// Whether field `index` still shows stored references from the edited feature.
    pub fn keeps_existing(&self, index: usize) -> bool {
        matches!(
            self.fields.get(index).map(|f| &f.value),
            Some(FieldValue::Selection {
                keep_existing: Some(_),
                ..
            })
        )
    }

    /// A key that changes whenever any input changes.
    pub fn inputs_key(&self) -> String {
        format!(
            "{:?}",
            self.fields.iter().map(|f| &f.value).collect::<Vec<_>>()
        )
    }

    /// Validate the inputs only (no state checks).
    pub fn validate_inputs(&self, design: &DesignView) -> Result<(), CommandError> {
        self.fields.iter().try_for_each(|f| f.validate(design))
    }

    /// Stop taking picks: clear the command's selection filter and the selection.
    pub fn release_selection(cx: &mut CommandContext<'_>) {
        cx.selection.set_command_filter(None);
        cx.selection.clear();
    }

    /// The selection field receiving picks, if any.
    pub fn active_field(&self) -> Option<usize> {
        self.active
    }

    /// Make selection field `index` the one that receives picks.
    pub fn focus(&mut self, index: usize, cx: &mut CommandContext<'_>) {
        self.activate(Some(index), cx, false);
    }

    /// Bring the dialog's selection fields up to date with the shared selection.
    pub fn sync_selection(&mut self, cx: &mut CommandContext<'_>) {
        self.sync_active(cx);
    }

    fn selection_bounds(
        &self,
        index: usize,
    ) -> Option<(crate::selection::SelectionFilter, usize, Option<usize>)> {
        match self.fields.get(index)?.spec.kind {
            InputKind::Selection { filter, min, max } => Some((filter, min, max)),
            _ => None,
        }
    }

    /// Make field `index` receive picks: show its picks as the selection and use its filter.
    fn activate(&mut self, index: Option<usize>, cx: &mut CommandContext<'_>, keep_current: bool) {
        self.active = index.filter(|i| self.selection_bounds(*i).is_some());
        match self.active {
            Some(i) => {
                let (filter, _, _) = self.selection_bounds(i).expect("checked above");
                // Install the field's filter first so its own picks pass it.
                cx.selection.set_command_filter(Some(filter));
                if !keep_current {
                    cx.selection.clear();
                    if let FieldValue::Selection { picked, .. } = &self.fields[i].value {
                        for e in picked.clone() {
                            cx.selection.pick(e, PickMode::Add);
                        }
                    }
                }
            }
            None => cx
                .selection
                .set_command_filter(Some(crate::selection::SelectionFilter::NONE)),
        }
    }

    /// Copy the shared selection into the active field and advance when it is full.
    fn sync_active(&mut self, cx: &mut CommandContext<'_>) {
        let Some(i) = self.active else { return };
        let Some((_, _, max)) = self.selection_bounds(i) else {
            return;
        };
        let mut current: Vec<EntityRef> = cx.selection.selected().to_vec();
        if let Some(max) = max
            && current.len() > max
        {
            // Newest picks win, like Fusion's single-selection fields.
            let excess = current.len() - max;
            for e in current.drain(..excess) {
                cx.selection.deselect(e);
            }
        }
        let full = max.is_some_and(|m| current.len() >= m);
        if let FieldValue::Selection {
            picked,
            keep_existing,
        } = &mut self.fields[i].value
            && *picked != current
        {
            if !current.is_empty() {
                *keep_existing = None;
            }
            *picked = current;
            if full {
                let next = (i + 1..self.fields.len()).find(|j| self.selection_bounds(*j).is_some());
                if next.is_some() {
                    self.activate(next, cx, false);
                }
            }
        }
    }

    fn field_ui(&mut self, index: usize, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        let palette = Palette::current(ui.ctx());
        let design: &DesignView = cx.design;
        let evaluated = self.fields[index].evaluate(design);
        let label = self.fields[index].spec.label;
        let kind = self.fields[index].spec.kind;
        let active = self.active == Some(index);
        let mut activate = None;
        match (&mut self.fields[index].value, kind) {
            (
                FieldValue::Selection {
                    picked,
                    keep_existing,
                },
                InputKind::Selection { min, .. },
            ) => {
                let (text, satisfied) = if !picked.is_empty() {
                    (
                        format!("{} {} selected", icons::X, picked.len()),
                        picked.len() >= min,
                    )
                } else if let Some(existing) = keep_existing {
                    (format!("{} {existing}", icons::CHECK), true)
                } else {
                    (format!("{} Select", icons::CURSOR), min == 0)
                };
                let fill = if active {
                    palette.accent
                } else {
                    palette.hover
                };
                let text_color = if active { Color32::WHITE } else { palette.text };
                let button = egui::Button::new(RichText::new(text).color(text_color))
                    .fill(fill)
                    .stroke(if satisfied {
                        Stroke::NONE
                    } else {
                        Stroke::new(1.0, palette.warning)
                    })
                    .min_size(egui::vec2(140.0, 0.0));
                let response = ui
                    .add(button)
                    .on_hover_text(format!("{label}: pick in the canvas or browser"));
                if response.clicked() {
                    if active && !picked.is_empty() {
                        picked.clear();
                        cx.selection.clear();
                    } else {
                        activate = Some(index);
                    }
                }
            }
            (FieldValue::Value { text }, InputKind::Value { dimension, .. }) => {
                ui.horizontal(|ui| {
                    let mut edit = egui::TextEdit::singleline(text)
                        .id_salt(("command-field", self.spec.id, index))
                        .desired_width(110.0);
                    if matches!(evaluated, Some(Err(_))) {
                        edit = edit.text_color(palette.error);
                    }
                    let response = ui.add(edit);
                    match &evaluated {
                        Some(Ok(v)) if !is_plain_literal(text) => {
                            ui.weak(units::format_value(*v, dimension, design.units));
                        }
                        Some(Err(e)) => {
                            ui.colored_label(palette.error, icons::WARNING)
                                .on_hover_text(e.to_string());
                        }
                        _ => {}
                    }
                    response.on_hover_text(match dimension {
                        Dimension::Length => "Length: e.g. 10, 25 mm, 1 in, width / 2",
                        Dimension::Angle => "Angle: e.g. 45, 0.5 rad",
                        Dimension::Scalar => "Number or expression",
                    });
                });
            }
            (FieldValue::Choice(selected), InputKind::Choice { options, .. }) => {
                egui::ComboBox::from_id_salt(("command-choice", self.spec.id, index))
                    .width(140.0)
                    .selected_text(options.get(*selected).copied().unwrap_or_default())
                    .show_ui(ui, |ui| {
                        for (i, option) in options.iter().enumerate() {
                            ui.selectable_value(selected, i, *option);
                        }
                    });
            }
            (FieldValue::Toggle(on), _) => {
                ui.checkbox(on, "");
            }
            (FieldValue::Text(text), _) => {
                ui.add(
                    egui::TextEdit::singleline(text)
                        .id_salt(("command-text", self.spec.id, index))
                        .desired_width(140.0),
                );
            }
            _ => {
                ui.label("?");
            }
        }
        if activate.is_some() {
            self.activate(activate, cx, false);
        }
    }
}

/// `10`, `10 mm`: no need to echo the evaluated value next to the field.
fn is_plain_literal(text: &str) -> bool {
    let t = text.trim();
    let digits_end = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(t.len());
    let rest = t[digits_end..].trim();
    digits_end > 0 && rest.chars().all(|c| c.is_ascii_alphabetic())
}

impl Command for DialogCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.spec
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        if let Behavior::Sketch { .. } = self.spec.behavior
            && cx.design.active_sketch.is_none()
        {
            *cx.message =
                Some("Sketch tools need an active sketch: use Create Sketch first".into());
        }
        // Keep a matching pre-selection, as Fusion does.
        let first = (0..self.fields.len()).find(|i| self.selection_bounds(*i).is_some());
        self.activate(first, cx, true);
        self.sync_active(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.sync_active(cx);
        egui::Grid::new(("command-grid", self.spec.id))
            .num_columns(2)
            .spacing([12.0, 6.0])
            .min_col_width(90.0)
            .show(ui, |ui| {
                for i in 0..self.fields.len() {
                    ui.label(self.fields[i].spec.label);
                    self.field_ui(i, ui, cx);
                    ui.end_row();
                }
            });
        if self.fields.is_empty() {
            ui.weak("Click in the canvas to place geometry.");
        }
    }

    fn hint(&self) -> String {
        if let Some(i) = self.active
            && let Some((filter, _, _)) = self.selection_bounds(i)
        {
            return format!(
                "{}: select {} ({})",
                self.spec.name,
                self.fields[i].spec.label.to_lowercase(),
                filter.describe()
            );
        }
        format!("{}: set options and press OK", self.spec.name)
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        if let Behavior::Sketch { .. } = self.spec.behavior
            && design.active_sketch.is_none()
        {
            return Err(CommandError::Unavailable(
                "No active sketch. Use Create Sketch first.".into(),
            ));
        }
        self.fields.iter().try_for_each(|f| f.validate(design))
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.sync_active(cx);
        self.validate(cx.design)?;
        // This generic dialog has no modeling behind it: it used to edit sample data,
        // which the real document replaced. Commands that build features (sketch,
        // extrude, revolve first) get their own command types as they are wired up.
        *cx.message = Some(format!(
            "{} is not available yet; nothing was changed",
            self.spec.name
        ));
        cx.selection.set_command_filter(None);
        cx.selection.clear();
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        cx.selection.set_command_filter(None);
        cx.selection.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::registry;
    use crate::selection::{EntityKind, Selection};
    use c360_model::Document;

    struct Harness {
        regen: c360_model::Regeneration,
        design: DesignView,
        document: Document,
        selection: Selection,
        message: Option<String>,
    }

    impl Harness {
        fn new() -> Self {
            let mut document = Document::new();
            document
                .add_user_parameter("width", "40 mm", c360_model::Unit::Millimeter, "")
                .unwrap();
            let regen = c360_model::Regeneration::default();
            Self {
                regen: regen.clone(),
                design: DesignView::project(
                    &document,
                    &regen,
                    "Test",
                    &crate::design::NodeStates::default(),
                ),
                document,
                selection: Selection::default(),
                message: None,
            }
        }

        fn cx(&mut self) -> CommandContext<'_> {
            CommandContext {
                regen: &self.regen,
                design: &self.design,
                document: &mut self.document,
                selection: &mut self.selection,
                message: &mut self.message,
            }
        }
    }

    const XY_PLANE: u64 = 15;

    #[test]
    fn preselection_is_kept() {
        let mut h = Harness::new();
        h.selection.pick(
            EntityRef::new(EntityKind::SketchProfile, 7),
            PickMode::Replace,
        );
        let mut cmd = DialogCommand::new(registry::find("press_pull").unwrap());
        cmd.begin(&mut h.cx());
        assert!(cmd.hint().contains("select"));
    }

    #[test]
    fn invalid_expression_blocks_commit() {
        let mut h = Harness::new();
        let mut cmd = DialogCommand::new(registry::find("offset_plane").unwrap());
        cmd.begin(&mut h.cx());
        h.selection.pick(
            EntityRef::new(EntityKind::Construction, XY_PLANE),
            PickMode::Add,
        );
        if let FieldValue::Value { text } = &mut cmd.fields[1].value {
            *text = "nope * 2".into();
        }
        let err = cmd.commit(&mut h.cx()).unwrap_err();
        assert_eq!(
            err,
            CommandError::InvalidValue {
                field: "Distance".into(),
                message: "unknown parameter `nope`".into()
            }
        );
        if let FieldValue::Value { text } = &mut cmd.fields[1].value {
            *text = "width / 4".into();
        }
        cmd.commit(&mut h.cx()).unwrap();
        assert!(h.message.as_deref().unwrap().contains("not available yet"));
        assert_eq!(h.selection.filter(), crate::selection::SelectionFilter::ALL);
    }

    #[test]
    fn single_pick_fields_advance_to_the_next_field() {
        let mut h = Harness::new();
        let mut cmd = DialogCommand::new(registry::find("split_body").unwrap());
        cmd.begin(&mut h.cx());
        assert_eq!(cmd.active, Some(0));
        h.selection
            .pick(EntityRef::new(EntityKind::Body, 1 << 41), PickMode::Add);
        cmd.sync_active(&mut h.cx());
        assert_eq!(cmd.active, Some(1), "full single-pick field hands over");
        assert!(
            h.selection.is_empty(),
            "next field starts with its own picks"
        );
    }

    #[test]
    fn sketch_tools_need_an_active_sketch() {
        let mut h = Harness::new();
        let mut line = DialogCommand::new(registry::find("polygon").unwrap());
        line.begin(&mut h.cx());
        assert!(matches!(
            line.validate(&h.design),
            Err(CommandError::Unavailable(_))
        ));
    }

    #[test]
    fn plain_literals() {
        assert!(is_plain_literal("10"));
        assert!(is_plain_literal("10 mm"));
        assert!(is_plain_literal("-2.5in"));
        assert!(!is_plain_literal("width"));
        assert!(!is_plain_literal("10 * 2"));
    }
}
