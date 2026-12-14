//! The Browser: the component/body/sketch tree with visibility eyes, expand/collapse,
//! selection and inline rename.

use egui::{Align, Layout, RichText, Sense, Stroke, UiBuilder, Vec2};

use super::Shell;
use super::widgets::panel_header;
use crate::design::{BrowserNode, DesignView, NodeId};
use crate::icons;
use crate::selection::{PickMode, Selection};
use crate::theme::Palette;

const ROW_HEIGHT: f32 = 20.0;

/// Browser state that is not part of the design.
#[derive(Debug, Default)]
pub(super) struct BrowserState {
    /// Node being renamed and the edit buffer.
    renaming: Option<(NodeId, String)>,
    /// Focus the rename field on the next frame.
    focus_rename: bool,
    /// The hovered entity was set by the tree (so the tree should clear it).
    hover_owned: bool,
}

/// What a row asked for; applied after the tree is drawn.
#[derive(Debug, Clone, PartialEq)]
enum RowAction {
    ToggleExpanded(NodeId),
    ToggleVisible(NodeId),
    Pick(NodeId, PickMode),
    Hover(Option<NodeId>),
    StartRename(NodeId),
    CommitRename(NodeId, String),
    CancelRename,
    /// Make a component the active one (Fusion's radio button).
    Activate(NodeId),
    /// Ground or unground an occurrence.
    Ground(NodeId, bool),
    /// Place another occurrence of a component next to this one.
    Duplicate(NodeId),
    /// Run a command with this row selected.
    Run(NodeId, &'static str),
    /// Edit the feature behind a row in its dialog.
    Edit(NodeId),
    /// Lock or unlock a joint.
    Lock(NodeId, bool),
    /// Update a linked component to its source design.
    UpdateLink(NodeId),
}

pub(super) fn show(shell: &mut Shell, ui: &mut egui::Ui) {
    let palette = Palette::current(ui.ctx());
    egui::Panel::left("browser")
        .default_size(250.0)
        .size_range(180.0..=480.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(palette.panel))
        .show(ui, |ui| {
            if panel_header(ui, "BROWSER", Some(icons::CARET_LEFT)) {
                shell.panels.browser = false;
            }
            let mut actions = Vec::new();
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let root = &shell.design.root;
                    tree(
                        ui,
                        root,
                        0,
                        true,
                        &shell.design,
                        &shell.selection,
                        &mut shell.browser,
                        &mut actions,
                    );
                });
            apply(shell, ui.ctx(), actions);
        });
}

#[allow(clippy::too_many_arguments)] // a recursive draw pass threading read-only context
fn tree(
    ui: &mut egui::Ui,
    node: &BrowserNode,
    depth: usize,
    parent_visible: bool,
    design: &DesignView,
    selection: &Selection,
    state: &mut BrowserState,
    actions: &mut Vec<RowAction>,
) {
    row(
        ui,
        node,
        depth,
        parent_visible,
        design,
        selection,
        state,
        actions,
    );
    if node.expanded {
        for child in &node.children {
            tree(
                ui,
                child,
                depth + 1,
                parent_visible && node.visible,
                design,
                selection,
                state,
                actions,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut egui::Ui,
    node: &BrowserNode,
    depth: usize,
    parent_visible: bool,
    design: &DesignView,
    selection: &Selection,
    state: &mut BrowserState,
    actions: &mut Vec<RowAction>,
) {
    let palette = Palette::current(ui.ctx());
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::click());
    let entity = node.entity();
    let selected = entity.is_some_and(|e| selection.contains(e));
    let hovered = entity.is_some() && entity == selection.hovered();
    let rolled_back = is_rolled_back(design, node.id);
    if selected {
        ui.painter().rect_filled(rect, 0.0, palette.selected);
    } else if response.hovered() || hovered {
        ui.painter().rect_filled(rect, 0.0, palette.hover);
    }
    if response.hovered() {
        actions.push(RowAction::Hover(Some(node.id)));
    }

    let mut row_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(4.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    row_ui.spacing_mut().item_spacing.x = 3.0;
    row_ui.add_space(depth as f32 * 14.0);

    // Expand caret.
    if node.children.is_empty() {
        row_ui.add_space(14.0);
    } else {
        let caret = if node.expanded {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        let caret = row_ui.add(
            egui::Button::new(RichText::new(caret).size(11.0).color(palette.text_weak))
                .frame(false)
                .min_size(Vec2::new(14.0, ROW_HEIGHT)),
        );
        if caret.clicked() {
            actions.push(RowAction::ToggleExpanded(node.id));
        }
    }

    // Visibility eye.
    let shown = node.visible && parent_visible;
    if node.kind.has_visibility() {
        let (eye, color) = if node.visible {
            (
                icons::EYE,
                if parent_visible {
                    palette.text
                } else {
                    palette.disabled
                },
            )
        } else {
            (icons::EYE_SLASH, palette.disabled)
        };
        let eye = row_ui
            .add(
                egui::Button::new(RichText::new(eye).size(13.0).color(color))
                    .frame(false)
                    .min_size(Vec2::new(16.0, ROW_HEIGHT)),
            )
            .on_hover_text(if node.visible { "Hide" } else { "Show" });
        if eye.clicked() {
            actions.push(RowAction::ToggleVisible(node.id));
        }
    } else {
        row_ui.add_space(16.0 + 3.0);
    }

    let text_color = if shown && !rolled_back {
        palette.text
    } else {
        palette.disabled
    };
    let icon_color = if node.kind == crate::design::NodeKind::Component {
        palette.accent
    } else {
        text_color
    };
    row_ui.label(RichText::new(node.kind.icon()).size(13.0).color(icon_color));
    if node.kind == crate::design::NodeKind::Component {
        let active = design.active_component == node.id;
        let radio = row_ui
            .add(
                egui::Button::new(
                    RichText::new(if active {
                        icons::RADIO_BUTTON
                    } else {
                        icons::CIRCLE
                    })
                    .size(12.0)
                    .color(if active {
                        palette.accent
                    } else {
                        palette.text_weak
                    }),
                )
                .frame(false)
                .min_size(Vec2::new(14.0, ROW_HEIGHT)),
            )
            .on_hover_text(if active {
                "Active component"
            } else {
                "Activate: new features go into this component"
            });
        if radio.clicked() && !active {
            actions.push(RowAction::Activate(node.id));
        }
        if design.grounded.contains(&node.id) {
            row_ui
                .label(
                    RichText::new(icons::PUSH_PIN)
                        .size(12.0)
                        .color(palette.text_weak),
                )
                .on_hover_text("Grounded");
        }
    }

    match &mut state.renaming {
        Some((id, buffer)) if *id == node.id => {
            let edit = row_ui.add(
                egui::TextEdit::singleline(buffer)
                    .desired_width(row_ui.available_width() - 4.0)
                    .id_salt(("browser-rename", node.id)),
            );
            if state.focus_rename {
                edit.request_focus();
                state.focus_rename = false;
            }
            if edit.lost_focus() {
                if row_ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    actions.push(RowAction::CancelRename);
                } else {
                    actions.push(RowAction::CommitRename(node.id, buffer.clone()));
                }
            }
        }
        _ => {
            let mut text = RichText::new(&node.name).color(text_color);
            if depth == 0 {
                text = text.strong();
            }
            row_ui.label(text);
            if design.active_sketch == Some(node.id) {
                row_ui.label(RichText::new("(editing)").small().color(palette.accent));
            }
            match design.linked.get(&node.id) {
                Some(true) => {
                    row_ui
                        .label(
                            RichText::new("(out of date)")
                                .small()
                                .color(palette.warning),
                        )
                        .on_hover_text("The source design changed: right-click › Update");
                }
                Some(false) => {
                    row_ui.label(RichText::new("(linked)").small().color(palette.text_weak));
                }
                None => {}
            }
        }
    }

    if response.clicked()
        && let Some(_) = entity
    {
        let mode = PickMode::from_modifiers(ui.input(|i| i.modifiers));
        actions.push(RowAction::Pick(node.id, mode));
    }
    if response.double_clicked() && node.renamable() {
        actions.push(RowAction::StartRename(node.id));
    }
    response.context_menu(|ui| {
        if node.kind == crate::design::NodeKind::Component {
            if design.active_component != node.id && ui.button("Activate Component").clicked() {
                actions.push(RowAction::Activate(node.id));
                ui.close();
            }
            if let Some(&outdated) = design.linked.get(&node.id)
                && ui
                    .add_enabled(outdated, egui::Button::new("Update"))
                    .clicked()
            {
                actions.push(RowAction::UpdateLink(node.id));
                ui.close();
            }
            if node.id != crate::design::node::ROOT {
                let grounded = design.grounded.contains(&node.id);
                if ui
                    .button(if grounded { "Unground" } else { "Ground" })
                    .clicked()
                {
                    actions.push(RowAction::Ground(node.id, !grounded));
                    ui.close();
                }
                if ui.button("Move/Copy").clicked() {
                    actions.push(RowAction::Run(node.id, "move_copy"));
                    ui.close();
                }
                if ui.button("Physical Material").clicked() {
                    actions.push(RowAction::Run(node.id, "physical_material"));
                    ui.close();
                }
                if ui.button("Copy and Paste").clicked() {
                    actions.push(RowAction::Duplicate(node.id));
                    ui.close();
                }
                if ui.button("Delete").clicked() {
                    actions.push(RowAction::Run(node.id, "delete"));
                    ui.close();
                }
            }
            ui.separator();
        }
        if node.kind == crate::design::NodeKind::Joint {
            if let Some(locked) = design.locked_joints.get(&node.id) {
                if ui.button("Edit Joint").clicked() {
                    actions.push(RowAction::Edit(node.id));
                    ui.close();
                }
                if ui.button("Drive Joint").clicked() {
                    actions.push(RowAction::Run(node.id, "drive_joints"));
                    ui.close();
                }
                if ui.button("Animate Joint").clicked() {
                    actions.push(RowAction::Run(node.id, "animate_joint"));
                    ui.close();
                }
                if ui.button("Motion Link").clicked() {
                    actions.push(RowAction::Run(node.id, "motion_link"));
                    ui.close();
                }
                if ui.button(if *locked { "Unlock" } else { "Lock" }).clicked() {
                    actions.push(RowAction::Lock(node.id, !locked));
                    ui.close();
                }
            }
            if ui.button("Delete").clicked() {
                actions.push(RowAction::Run(node.id, "delete"));
                ui.close();
            }
            ui.separator();
        }
        if matches!(
            node.kind,
            crate::design::NodeKind::Body | crate::design::NodeKind::MeshBody
        ) {
            if ui.button("Create Components from Bodies").clicked() {
                actions.push(RowAction::Run(node.id, "create_components_from_bodies"));
                ui.close();
            }
            if ui.button("Move/Copy").clicked() {
                actions.push(RowAction::Run(node.id, "move_copy"));
                ui.close();
            }
            ui.separator();
        }
        if node.renamable() && ui.button("Rename").clicked() {
            actions.push(RowAction::StartRename(node.id));
            ui.close();
        }
        if node.kind.has_visibility() {
            let label = if node.visible { "Hide" } else { "Show" };
            if ui.button(label).clicked() {
                actions.push(RowAction::ToggleVisible(node.id));
                ui.close();
            }
        }
        if !node.children.is_empty() {
            let label = if node.expanded { "Collapse" } else { "Expand" };
            if ui.button(label).clicked() {
                actions.push(RowAction::ToggleExpanded(node.id));
                ui.close();
            }
        }
    });
    if selected {
        ui.painter().vline(
            rect.left() + 1.0,
            rect.y_range(),
            Stroke::new(2.0, palette.accent),
        );
    }
}

/// Rename the model object behind a browser row.
fn rename(shell: &mut Shell, ctx: &egui::Context, id: NodeId, name: &str) {
    if name.is_empty() || shell.design.root.find(id).is_some_and(|n| n.name == name) {
        return;
    }
    // Occurrence rows show "Name:2"; the number is not part of the component's name.
    let name = match crate::design::node_occurrence(id) {
        Some(_) => match name.rsplit_once(':') {
            Some((base, n)) if !base.is_empty() && n.parse::<u32>().is_ok() => base,
            _ => name,
        },
        None => name,
    };
    if id == crate::design::node::ROOT {
        shell.document_name = name.to_owned();
        shell.refresh_view();
    } else if let Some(feature) = crate::design::node_feature(id) {
        shell.edit_document(ctx, |d| d.rename_feature(feature, name));
    } else if let Some(occ) = crate::design::node_occurrence(id) {
        if let Some(component) = shell.document.occurrence(occ).map(|o| o.component) {
            shell.edit_document(ctx, |d| d.rename_component(component, name));
        }
    } else if let Some(body) = crate::design::node_body(id) {
        shell.edit_document(ctx, |d| d.rename_body(body, Some(name)));
    }
}

/// Whether the feature that produced this node is after the rollback marker.
fn is_rolled_back(design: &DesignView, node: NodeId) -> bool {
    design
        .timeline
        .iter()
        .position(|f| f.node == Some(node))
        .is_some_and(|i| i >= design.marker)
}

fn apply(shell: &mut Shell, ctx: &egui::Context, actions: Vec<RowAction>) {
    let mut hovered_any = false;
    for action in actions {
        match action {
            RowAction::ToggleExpanded(id) => {
                if let Some(node) = shell.design.root.find_mut(id) {
                    node.expanded = !node.expanded;
                    shell.node_states.expanded.insert(id, node.expanded);
                }
            }
            RowAction::ToggleVisible(id) => shell.toggle_visibility(id),
            RowAction::Pick(id, mode) => {
                if let Some(entity) = shell.design.root.find(id).and_then(BrowserNode::entity)
                    && !shell.selection.pick(entity, mode)
                {
                    let allowed = shell.selection.filter().describe();
                    shell.notify(ctx, format!("Can't select that here (allowed: {allowed})"));
                }
            }
            RowAction::Hover(id) => {
                hovered_any = true;
                let entity = id
                    .and_then(|id| shell.design.root.find(id))
                    .and_then(BrowserNode::entity);
                shell.selection.set_hovered(entity);
            }
            RowAction::StartRename(id) => {
                if let Some(node) = shell.design.root.find(id) {
                    shell.browser.renaming = Some((id, node.name.clone()));
                    shell.browser.focus_rename = true;
                }
            }
            RowAction::CommitRename(id, name) => {
                shell.browser.renaming = None;
                rename(shell, ctx, id, name.trim());
            }
            RowAction::CancelRename => shell.browser.renaming = None,
            RowAction::Activate(id) => shell.activate_component_row(ctx, id),
            RowAction::Edit(id) => {
                if let Some(feature) = crate::design::node_feature(id) {
                    shell.edit_feature(ctx, feature);
                }
            }
            RowAction::Lock(id, locked) => {
                if let Some(feature) = crate::design::node_feature(id) {
                    shell.edit_document(ctx, |d| {
                        crate::command::joints::set_locked(d, feature, locked)
                            .map_err(c360_model::ModelError::Invalid)
                    });
                }
            }
            RowAction::UpdateLink(id) => {
                if let Some(c) = crate::design::node_occurrence(id)
                    .and_then(|o| shell.document.occurrence(o))
                    .map(|o| o.component)
                {
                    shell.update_links(ctx, Some(c));
                }
            }
            RowAction::Ground(id, grounded) => {
                if let Some(occ) = crate::design::node_occurrence(id) {
                    shell.edit_document(ctx, |d| d.set_occurrence_grounded(occ, grounded));
                }
            }
            RowAction::Duplicate(id) => {
                if let Some(occ) = crate::design::node_occurrence(id) {
                    shell.edit_document(ctx, |d| {
                        crate::command::assemble::move_occurrence(
                            d,
                            occ,
                            &c360_core_math::Rigid3::identity(),
                            true,
                        )
                        .map(|_| ())
                    });
                    shell.notify(ctx, "Pasted a copy in place; use Move/Copy to place it");
                }
            }
            RowAction::Run(id, command) => {
                if let Some(entity) = shell.design.root.find(id).and_then(BrowserNode::entity) {
                    shell.selection.clear();
                    shell.selection.pick(entity, PickMode::Add);
                }
                shell.run_id(ctx, command);
            }
        }
    }
    // Clear browser-driven pre-highlight when the pointer leaves the tree; the viewport
    // sets its own hover while the pointer is over it.
    if !hovered_any && shell.browser.hover_owned {
        shell.selection.set_hovered(None);
    }
    shell.browser.hover_owned = hovered_any;
}
