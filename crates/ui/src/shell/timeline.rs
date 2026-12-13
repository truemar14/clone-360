//! The Timeline: feature history with playback controls and a draggable rollback marker.

use egui::{Align, Layout, RichText, Sense, Stroke, Vec2};

use c360_model::FeatureId;

use super::Shell;
use super::widgets::icon_button;
use crate::design::Health;
use crate::icons;
use crate::selection::{EntityKind, EntityRef, PickMode};
use crate::theme::Palette;

/// Seconds between steps while playing.
const PLAY_STEP: f64 = 0.35;
const CELL: Vec2 = Vec2::new(26.0, 24.0);

#[derive(Debug, Default)]
pub(super) struct TimelineState {
    selected: Option<FeatureId>,
    playing: bool,
    last_step: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum TimelineAction {
    SetMarker(usize),
    Select(FeatureId),
    Edit(FeatureId),
    ToggleSuppress(FeatureId),
    Delete(FeatureId),
    /// Move a feature to a new timeline index (its index after the move).
    Move(FeatureId, usize),
}

pub(super) fn show(shell: &mut Shell, ui: &mut egui::Ui) {
    let palette = Palette::current(ui.ctx());
    let ctx = ui.ctx().clone();
    advance_playback(shell, &ctx);
    egui::Panel::bottom("timeline")
        .exact_size(36.0)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(palette.timeline)
                .stroke(Stroke::new(1.0, palette.border))
                .inner_margin(egui::Margin::symmetric(6, 3)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let mut actions = Vec::new();
                controls(shell, ui, palette, &mut actions);
                ui.separator();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.menu_button(
                        RichText::new(icons::GEAR_SIX).color(palette.text_weak),
                        |ui| {
                            if ui.button("Hide Timeline").clicked() {
                                shell.panels.timeline = false;
                                ui.close();
                            }
                        },
                    )
                    .response
                    .on_hover_text("Timeline settings");
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        features(shell, ui, palette, &mut actions);
                    });
                });
                apply(shell, &ctx, actions);
            });
        });
}

fn controls(
    shell: &mut Shell,
    ui: &mut egui::Ui,
    palette: &Palette,
    actions: &mut Vec<TimelineAction>,
) {
    ui.spacing_mut().item_spacing.x = 0.0;
    let marker = shell.design.marker;
    let end = shell.design.timeline.len();
    if icon_button(
        ui,
        icons::SKIP_BACK,
        14.0,
        palette.text,
        "Move to beginning",
    )
    .clicked()
    {
        actions.push(TimelineAction::SetMarker(0));
    }
    if icon_button(
        ui,
        icons::CARET_LEFT,
        14.0,
        palette.text,
        "Move to previous step",
    )
    .clicked()
    {
        actions.push(TimelineAction::SetMarker(marker.saturating_sub(1)));
    }
    let (icon, tip) = if shell.timeline.playing {
        (icons::PAUSE, "Pause")
    } else {
        (icons::PLAY, "Play")
    };
    if icon_button(ui, icon, 14.0, palette.text, tip).clicked() {
        set_playing(shell, !shell.timeline.playing);
        if shell.timeline.playing && marker >= end {
            actions.push(TimelineAction::SetMarker(0));
        }
    }
    if icon_button(
        ui,
        icons::CARET_RIGHT,
        14.0,
        palette.text,
        "Move to next step",
    )
    .clicked()
    {
        actions.push(TimelineAction::SetMarker((marker + 1).min(end)));
    }
    if icon_button(ui, icons::SKIP_FORWARD, 14.0, palette.text, "Move to end").clicked() {
        actions.push(TimelineAction::SetMarker(end));
    }
}

fn features(
    shell: &mut Shell,
    ui: &mut egui::Ui,
    palette: &Palette,
    actions: &mut Vec<TimelineAction>,
) {
    egui::ScrollArea::horizontal()
        .auto_shrink([false, true])
        .stick_to_right(true)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_space(4.0);
                let mut cells = Vec::with_capacity(shell.design.timeline.len());
                // The feature being dragged to a new place, and whether it was dropped.
                let mut dragged: Option<(usize, FeatureId, bool)> = None;
                for (i, feature) in shell.design.timeline.iter().enumerate() {
                    let rolled_back = i >= shell.design.marker;
                    let selected = shell.timeline.selected == Some(feature.id);
                    let (rect, response) = ui.allocate_exact_size(CELL, Sense::click_and_drag());
                    cells.push(rect);
                    if response.dragged() || response.drag_stopped() {
                        dragged = Some((i, feature.id, response.drag_stopped()));
                    }
                    if selected {
                        ui.painter().rect_filled(rect, 2.0, palette.selected);
                    } else if response.hovered() {
                        ui.painter().rect_filled(rect, 2.0, palette.hover);
                    }
                    let color = if rolled_back || feature.suppressed {
                        palette.disabled
                    } else {
                        match feature.health {
                            Health::Ok => crate::shell::toolbar::group_color("CREATE", palette),
                            Health::Warning => palette.warning,
                            Health::Error => palette.error,
                        }
                    };
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        feature.kind.icon(),
                        egui::FontId::proportional(16.0),
                        color,
                    );
                    if feature.health != Health::Ok {
                        ui.painter().hline(
                            rect.x_range().shrink(4.0),
                            rect.bottom() - 1.0,
                            Stroke::new(2.0, color),
                        );
                    }
                    if feature.suppressed {
                        ui.painter().line_segment(
                            [rect.left_bottom(), rect.right_top()],
                            Stroke::new(1.0, palette.disabled),
                        );
                    }
                    let response = response.on_hover_ui(|ui| {
                        ui.strong(&feature.name);
                        for (label, value) in &feature.inputs {
                            ui.label(format!("{label}: {value}"));
                        }
                        match feature.health {
                            Health::Warning => {
                                ui.colored_label(palette.warning, "Computed with warnings");
                            }
                            Health::Error => {
                                ui.colored_label(palette.error, "Failed to compute");
                            }
                            Health::Ok => {}
                        }
                        if let Some(message) = &feature.message {
                            ui.label(message);
                        }
                        ui.weak("Double-click to edit, drag to reorder");
                    });
                    if response.clicked() {
                        actions.push(TimelineAction::Select(feature.id));
                    }
                    if response.double_clicked() {
                        actions.push(TimelineAction::Edit(feature.id));
                    }
                    response.context_menu(|ui| {
                        if ui.button("Edit Feature").clicked() {
                            actions.push(TimelineAction::Edit(feature.id));
                            ui.close();
                        }
                        if ui.button("Roll History Marker Here").clicked() {
                            actions.push(TimelineAction::SetMarker(i + 1));
                            ui.close();
                        }
                        let suppress = if feature.suppressed {
                            "Unsuppress Features"
                        } else {
                            "Suppress Features"
                        };
                        if ui.button(suppress).clicked() {
                            actions.push(TimelineAction::ToggleSuppress(feature.id));
                            ui.close();
                        }
                        if ui.button("Delete").clicked() {
                            actions.push(TimelineAction::Delete(feature.id));
                            ui.close();
                        }
                    });
                }
                ui.add_space(4.0);
                marker_handle(ui, palette, &cells, shell.design.marker, actions);
                if let Some((from, id, dropped)) = dragged
                    && let Some(pos) = ui.ctx().pointer_latest_pos()
                {
                    reorder(ui, palette, &cells, from, id, dropped, pos.x, actions);
                }
            });
        });
}

/// While a feature is dragged along the timeline, show where it would land; on drop,
/// move it there. The document refuses moves that break dependencies or cross the
/// marker, and the reason shows as a notification.
#[allow(clippy::too_many_arguments)]
fn reorder(
    ui: &egui::Ui,
    palette: &Palette,
    cells: &[egui::Rect],
    from: usize,
    id: FeatureId,
    dropped: bool,
    x: f32,
    actions: &mut Vec<TimelineAction>,
) {
    let target = drop_index(cells, from, x);
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    if target != from {
        // The gap the feature would go into, counted among all cells.
        let gap = if target > from { target + 1 } else { target };
        let gx = match gap.checked_sub(1).and_then(|i| cells.get(i)) {
            Some(cell) => cell.right() + 3.0,
            None => cells[0].left() - 3.0,
        };
        ui.painter()
            .vline(gx, cells[0].y_range(), Stroke::new(2.0, palette.accent));
    }
    if dropped && target != from {
        actions.push(TimelineAction::Move(id, target));
    }
}

/// The index a feature dragged from `from` lands on when dropped at `x`: the number of
/// other features whose cells are left of `x`.
fn drop_index(cells: &[egui::Rect], from: usize, x: f32) -> usize {
    cells
        .iter()
        .enumerate()
        .filter(|(i, c)| *i != from && c.center().x < x)
        .count()
}

/// Draw the rollback marker after the `marker`-th cell; dragging snaps it to the gap
/// nearest the pointer.
fn marker_handle(
    ui: &mut egui::Ui,
    palette: &Palette,
    cells: &[egui::Rect],
    marker: usize,
    actions: &mut Vec<TimelineAction>,
) {
    let Some(first) = cells.first() else { return };
    let x = match marker.checked_sub(1).and_then(|i| cells.get(i)) {
        Some(cell) => cell.right() + 3.0,
        None => first.left() - 3.0,
    };
    let rect =
        egui::Rect::from_center_size(egui::pos2(x, first.center().y), Vec2::new(8.0, CELL.y));
    let response = ui.interact(rect, ui.make_persistent_id("history-marker"), Sense::drag());
    let color = if response.dragged() || response.hovered() {
        palette.accent
    } else {
        palette.text_weak
    };
    let painter = ui.painter();
    painter.rect_filled(
        egui::Rect::from_center_size(rect.center(), Vec2::new(3.0, CELL.y)),
        1.0,
        color,
    );
    painter.rect_filled(
        egui::Rect::from_center_size(rect.center_top() + Vec2::new(0.0, 3.0), Vec2::new(8.0, 6.0)),
        1.0,
        color,
    );
    let response = response
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
        .on_hover_text("History marker: drag to roll back");
    if response.dragged()
        && let Some(pos) = response.interact_pointer_pos()
    {
        let target = cells.iter().filter(|c| c.center().x < pos.x).count();
        if target != marker {
            actions.push(TimelineAction::SetMarker(target));
        }
    }
}

/// Stop playback, if it is running.
pub(super) fn stop_playback(shell: &mut Shell) {
    set_playing(shell, false);
}

/// Start or stop playback. The marker moves of one playback undo as a single step.
fn set_playing(shell: &mut Shell, playing: bool) {
    if playing == shell.timeline.playing {
        return;
    }
    if playing {
        // A running command's history group must close before playback opens its own.
        shell.cancel_active();
    }
    shell.timeline.playing = playing;
    if playing {
        shell.document.begin_group("Play timeline");
    } else {
        shell.document.end_group();
    }
}

fn advance_playback(shell: &mut Shell, ctx: &egui::Context) {
    if !shell.timeline.playing {
        return;
    }
    let now = ctx.input(|i| i.time);
    if now - shell.timeline.last_step >= PLAY_STEP {
        shell.timeline.last_step = now;
        if shell.design.marker >= shell.design.timeline.len() {
            set_playing(shell, false);
        } else {
            let next = shell.design.marker + 1;
            shell.edit_document(ctx, |d| d.set_marker(next));
        }
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(PLAY_STEP));
}

fn apply(shell: &mut Shell, ctx: &egui::Context, actions: Vec<TimelineAction>) {
    for action in actions {
        match action {
            TimelineAction::SetMarker(m) => shell.edit_document(ctx, |d| d.set_marker(m)),
            TimelineAction::Select(id) => {
                shell.timeline.selected = Some(id);
                let node = shell
                    .design
                    .timeline
                    .iter()
                    .find(|f| f.id == id)
                    .and_then(|f| f.node);
                // The feature's browser row if it has one (sketches, planes), else the
                // feature itself, which patterns and mirrors take.
                let entity = node
                    .and_then(|n| shell.design.root.find(n))
                    .and_then(|n| n.entity())
                    .unwrap_or_else(|| {
                        EntityRef::new(EntityKind::Feature, crate::design::feature_node(id))
                    });
                let mode = PickMode::from_modifiers(ctx.input(|i| i.modifiers));
                shell.selection.pick(entity, mode);
            }
            TimelineAction::Edit(id) => shell.edit_feature(ctx, id),
            TimelineAction::ToggleSuppress(id) => {
                let suppressed = shell.document.feature(id).is_some_and(|n| n.suppressed);
                shell.edit_document(ctx, |d| d.set_suppressed(id, !suppressed));
            }
            TimelineAction::Move(id, to) => shell.edit_document(ctx, |d| d.move_feature(id, to)),
            TimelineAction::Delete(id) => {
                shell.edit_document(ctx, |d| d.delete_feature(id));
                if shell.timeline.selected == Some(id) {
                    shell.timeline.selected = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(n: usize) -> Vec<egui::Rect> {
        (0..n)
            .map(|i| egui::Rect::from_min_size(egui::pos2(i as f32 * 30.0, 0.0), CELL))
            .collect()
    }

    #[test]
    fn dropping_picks_the_gap_under_the_pointer() {
        let cells = cells(4); // centres at 13, 43, 73, 103
        assert_eq!(drop_index(&cells, 0, 50.0), 1, "past the second cell");
        assert_eq!(drop_index(&cells, 0, 200.0), 3, "to the end");
        assert_eq!(drop_index(&cells, 3, 0.0), 0, "to the start");
        assert_eq!(drop_index(&cells, 1, 40.0), 1, "on itself: no move");
    }
}
