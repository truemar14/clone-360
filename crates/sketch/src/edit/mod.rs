//! Sketch editing tools: trim, extend, break, offset, mirror, patterns, fillet, chamfer and
//! projection of 3D geometry.
//!
//! Every tool edits the sketch in place without solving it, the way Fusion 360 applies a
//! tool and then lets the solver run on the next drag. Tools keep the user's constraints
//! where they still mean the same thing, add the constraints Fusion adds (coincident ends on
//! the cutting curve, collinear pieces, tangent fillets, symmetric mirror copies), and
//! report what they created, changed and removed in an [`EditResult`] so the caller (the
//! model's sketch feature, the UI's selection) can follow along.

mod copy;
mod corner;
mod offset;
mod project;
mod trim;

pub use copy::{CircularPattern, RectangularPattern};
pub use project::Projectable;

use c360_core_math::Point2;
use c360_geometry::Curve2;

use crate::constraint::Constraint;
use crate::curve::SketchCurve;
use crate::entity::{Entity, EntityId, EntityKind};
use crate::profile::{self, Geom};
use crate::sketch::{Sketch, SketchError};

/// Why an editing tool could not be applied. The sketch is unchanged when a tool fails.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EditError {
    /// An entity was missing or of the wrong kind.
    #[error(transparent)]
    Sketch(#[from] SketchError),
    /// The entity is not a curve the tool can work on.
    #[error("{tool} does not support {kind} entities")]
    UnsupportedCurve {
        /// The tool.
        tool: &'static str,
        /// The entity kind given.
        kind: &'static str,
    },
    /// Extend found no curve to extend to.
    #[error("nothing to extend to")]
    NothingToExtend,
    /// Fillet or chamfer needs two curves meeting at a corner.
    #[error("the curves do not meet at a corner")]
    NoCorner,
    /// The fillet radius or chamfer distance does not fit on the curves.
    #[error("{0} does not fit at this corner")]
    TooLarge(&'static str),
    /// The curves selected for offset do not form one chain.
    #[error("the selected curves do not form a single connected chain")]
    NotAChain,
    /// The offset distance collapses a curve (an arc or circle of zero or negative radius).
    #[error("the offset distance collapses a curve")]
    OffsetCollapses,
    /// A count, distance or other input is out of range.
    #[error("invalid input: {0}")]
    InvalidInput(&'static str),
}

/// What an editing tool did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditResult {
    /// New entities (points and curves), in creation order.
    pub created: Vec<EntityId>,
    /// Existing entities whose geometry or references changed.
    pub modified: Vec<EntityId>,
    /// Entities that were deleted.
    pub removed: Vec<EntityId>,
}

impl EditResult {
    /// The new curves (not points) the tool created.
    pub fn created_curves<'s>(&'s self, sketch: &'s Sketch) -> impl Iterator<Item = EntityId> + 's {
        self.created
            .iter()
            .copied()
            .filter(|id| sketch.entity(*id).is_some_and(|e| e.kind.is_curve()))
    }

    fn removed_entities(&mut self, ids: impl IntoIterator<Item = EntityId>) {
        for id in ids {
            self.created.retain(|c| *c != id);
            self.modified.retain(|c| *c != id);
            if !self.removed.contains(&id) {
                self.removed.push(id);
            }
        }
    }

    fn modified_entity(&mut self, id: EntityId) {
        if !self.modified.contains(&id) && !self.created.contains(&id) {
            self.modified.push(id);
        }
    }
}

/// Which end of an open curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Start,
    End,
}

/// A place where a curve meets another curve: the parameter on the curve, the position, and
/// the other curve.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Meeting {
    pub(crate) t: f64,
    pub(crate) pos: Point2,
    pub(crate) other: EntityId,
}

impl Sketch {
    fn require_curve(&self, id: EntityId) -> Result<SketchCurve, EditError> {
        let e = self.entity(id).ok_or(SketchError::UnknownEntity(id))?;
        self.curve(id).ok_or(EditError::UnsupportedCurve {
            tool: "this tool",
            kind: e.kind.name(),
        })
    }

    /// A rough size of the sketch, for tolerances: the diagonal of all points (at least 1).
    pub(crate) fn extent(&self) -> f64 {
        let mut b = c360_core_math::Aabb2::EMPTY;
        for (id, e) in self.entities() {
            match &e.kind {
                EntityKind::Point { position } => b.include(position),
                k if k.is_curve() => {
                    if let Some(c) = self.curve(id) {
                        b = b.union(&c.bounding_box(c.domain()));
                    }
                }
                _ => {}
            }
        }
        if b.is_empty() {
            1.0
        } else {
            b.diagonal().max(1.0)
        }
    }

    /// Linear tolerance for deciding coincidence in editing tools.
    pub(crate) fn edit_tol(&self) -> f64 {
        1e-8 * self.extent()
    }

    /// Where `curve` (not necessarily an entity of the sketch) meets every other curve of
    /// the sketch except `exclude`, sorted by parameter.
    pub(crate) fn meetings(&self, curve: &Geom, exclude: &[EntityId]) -> Vec<Meeting> {
        let others: Vec<(EntityId, Geom)> = self
            .entities()
            .filter(|(id, e)| e.kind.is_curve() && !exclude.contains(id))
            .filter_map(|(id, _)| Some((id, Geom::of(self, id)?)))
            .collect();
        let tol = self.edit_tol();
        let mut out: Vec<Meeting> = Vec::new();
        for (t, pos, j) in profile::meetings(curve, &others, tol) {
            out.push(Meeting {
                t,
                pos,
                other: others[j].0,
            });
        }
        out.sort_by(|a, b| a.t.total_cmp(&b.t));
        out
    }

    /// The point entity at an end of an open curve entity.
    pub(crate) fn end_point(&self, curve: EntityId, end: End) -> Option<EntityId> {
        match &self.entity(curve)?.kind {
            EntityKind::Line { start, end: e } | EntityKind::Arc { start, end: e, .. } => {
                Some(if end == End::Start { *start } else { *e })
            }
            EntityKind::Spline { control_points, .. } => Some(if end == End::Start {
                *control_points.first()?
            } else {
                *control_points.last()?
            }),
            _ => None,
        }
    }

    /// Point the given end of a line, arc or spline at another point entity.
    pub(crate) fn set_end_point(&mut self, curve: EntityId, end: End, point: EntityId) {
        let Some(e) = self.entity_mut(curve) else {
            return;
        };
        match &mut e.kind {
            EntityKind::Line { start, end: e } | EntityKind::Arc { start, end: e, .. } => {
                if end == End::Start {
                    *start = point;
                } else {
                    *e = point;
                }
            }
            EntityKind::Spline { control_points, .. } => {
                let i = if end == End::Start {
                    0
                } else {
                    control_points.len() - 1
                };
                control_points[i] = point;
            }
            _ => {}
        }
    }

    /// Whether any curve other than `except` is defined on `point`.
    pub(crate) fn point_used(&self, point: EntityId, except: &[EntityId]) -> bool {
        self.entities()
            .any(|(id, e)| !except.contains(&id) && e.kind.defining_points().contains(&point))
    }

    /// Move one end of a curve to a new point entity at `pos`. The old end point is deleted
    /// (with its constraints) when nothing else uses it. Returns the new point.
    pub(crate) fn detach_end(
        &mut self,
        curve: EntityId,
        end: End,
        pos: Point2,
        result: &mut EditResult,
    ) -> EntityId {
        let old = self.end_point(curve, end).expect("open curve");
        let fixed = self.entity(old).is_some_and(|e| e.fixed);
        let new = self.add_point(pos);
        if fixed {
            self.entity_mut(new).expect("just added").fixed = true;
        }
        result.created.push(new);
        self.set_end_point(curve, end, new);
        result.modified_entity(curve);
        self.remove_if_orphan(old, result);
        new
    }

    /// Delete a point entity that no curve uses any more (unless it was in the sketch on
    /// its own before: only call this for former defining points).
    pub(crate) fn remove_if_orphan(&mut self, point: EntityId, result: &mut EditResult) {
        if self.entity(point).is_some() && !self.point_used(point, &[]) {
            let removed = self.remove_entity(point).expect("live point");
            result.removed_entities(removed);
        }
    }

    /// Delete a curve and those of its defining points nothing else uses.
    pub(crate) fn remove_curve(&mut self, curve: EntityId, result: &mut EditResult) {
        let points = self
            .entity(curve)
            .map(|e| e.kind.defining_points())
            .unwrap_or_default();
        if let Ok(removed) = self.remove_entity(curve) {
            result.removed_entities(removed);
        }
        for p in points {
            self.remove_if_orphan(p, result);
        }
    }

    /// Drop the constraints on `curve` that pin where its ends are (length, midpoint,
    /// equal length, symmetric lines, end-point tangency and curvature), because trimming,
    /// extending or splitting moved an end.
    pub(crate) fn drop_end_constraints(&mut self, curve: EntityId) {
        let is_line = matches!(
            self.entity(curve).map(|e| &e.kind),
            Some(EntityKind::Line { .. })
        );
        let ids: Vec<_> = self
            .constraints()
            .filter(|(_, c)| match c {
                Constraint::Length { line, .. } => *line == curve,
                Constraint::Midpoint { curve: c, .. } => *c == curve,
                Constraint::Equal(a, b) => is_line && (*a == curve || *b == curve),
                Constraint::Symmetric { a, b, .. } => is_line && (*a == curve || *b == curve),
                Constraint::Curvature(a, b) => *a == curve || *b == curve,
                Constraint::Tangent(a, b) => {
                    (*a == curve || *b == curve)
                        && [*a, *b].iter().any(|e| {
                            matches!(
                                self.entity(*e).map(|e| &e.kind),
                                Some(EntityKind::Spline { .. })
                            )
                        })
                }
                _ => false,
            })
            .map(|(id, _)| id)
            .collect();
        for id in ids {
            let _ = self.remove_constraint(id);
        }
    }

    /// Constrain `point` (at `pos`) onto `other`: to the other curve's end point when `pos`
    /// is there, otherwise point-on-curve (skipped for splines, which do not support it).
    pub(crate) fn attach_point(&mut self, point: EntityId, other: EntityId, pos: Point2) {
        let tol = 10.0 * self.edit_tol();
        let ends = self
            .entity(other)
            .map(|e| e.kind.defining_points())
            .unwrap_or_default();
        let is_center_kind = matches!(
            self.entity(other).map(|e| &e.kind),
            Some(EntityKind::Circle { .. } | EntityKind::Arc { .. } | EntityKind::Ellipse { .. })
        );
        for (i, p) in ends.iter().enumerate() {
            // A circle's, arc's or ellipse's first defining point is its centre.
            if is_center_kind && i == 0 {
                continue;
            }
            if *p != point && self.point(*p).is_some_and(|q| (q - pos).norm() <= tol) {
                let _ = self.add_constraint(Constraint::Coincident(point, *p));
                return;
            }
        }
        let _ = self.add_constraint(Constraint::Coincident(point, other));
    }

    /// Add an entity of `kind` with the construction flag of `like`.
    pub(crate) fn add_like(&mut self, kind: EntityKind, like: EntityId) -> EntityId {
        let construction = self.entity(like).is_some_and(|e| e.construction);
        self.add_entity(Entity {
            kind,
            construction,
            fixed: false,
        })
        .expect("editing tools reference live points")
    }
}

#[cfg(test)]
pub(crate) fn assert_close(a: Point2, b: Point2) {
    assert!((a - b).norm() < 1e-9, "{a:?} != {b:?}");
}
