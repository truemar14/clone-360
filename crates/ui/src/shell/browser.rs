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
    if id == crate::design::node::ROOT {
        shell.document_name = name.to_owned();
        shell.refresh_view();
    } else if let Some(feature) = crate::design::node_feature(id) {
        shell.edit_document(ctx, |d| d.rename_feature(feature, name));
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
        }
    }
    // Clear browser-driven pre-highlight when the pointer leaves the tree; the viewport
    // sets its own hover while the pointer is over it.
    if !hovered_any && shell.browser.hover_owned {
        shell.selection.set_hovered(None);
    }
    shell.browser.hover_owned = hovered_any;
}
