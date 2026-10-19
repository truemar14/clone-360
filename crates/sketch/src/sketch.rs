//! The sketch document: a plane, its entities and constraints.

use c360_core_math::{Point2, Point3, Vector3};

use crate::constraint::{Constraint, ConstraintId};
use crate::entity::{Entity, EntityId, EntityKind};

/// Errors from editing a sketch.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SketchError {
    /// The id does not refer to a live entity.
    #[error("no entity {0:?} in the sketch")]
    UnknownEntity(EntityId),
    /// The id does not refer to a live constraint.
    #[error("no constraint {0:?} in the sketch")]
    UnknownConstraint(ConstraintId),
    /// A constraint or curve was given an entity of the wrong kind.
    #[error("{context}: entity {entity:?} is a {found}, expected {expected}")]
    WrongKind {
        /// What was being built.
        context: &'static str,
        /// The offending entity.
        entity: EntityId,
        /// Its kind.
        found: &'static str,
        /// What was expected.
        expected: &'static str,
    },
    /// The entity combination is valid geometry but not a supported constraint.
    #[error("{0}")]
    Unsupported(&'static str),
    /// A constraint references the same entity twice where two distinct entities are needed.
    #[error("{0} needs two distinct entities")]
    SameEntity(&'static str),
    /// A spline needs at least two control points.
    #[error("a spline needs at least two control points")]
    SplineTooShort,
}

/// The plane a sketch lives on: an origin and an orthonormal in-plane basis, in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SketchPlane {
    /// Model-space position of the sketch origin.
    pub origin: Point3,
    /// Model-space direction of the sketch x axis (unit length).
    pub x_axis: Vector3,
    /// Model-space direction of the sketch y axis (unit length, perpendicular to `x_axis`).
    pub y_axis: Vector3,
}

impl SketchPlane {
    /// The model XY plane.
    pub const XY: Self = Self {
        origin: Point3::new(0.0, 0.0, 0.0),
        x_axis: Vector3::new(1.0, 0.0, 0.0),
        y_axis: Vector3::new(0.0, 1.0, 0.0),
    };

    /// A plane from an origin and two in-plane directions; `y_hint` is orthogonalised against
    /// `x_axis`. Returns `None` if the directions are zero or parallel.
    pub fn new(origin: Point3, x_axis: Vector3, y_hint: Vector3) -> Option<Self> {
        let x = x_axis.try_normalize(1e-12)?;
        let y = (y_hint - x * x.dot(&y_hint)).try_normalize(1e-12)?;
        Some(Self {
            origin,
            x_axis: x,
            y_axis: y,
        })
    }

    /// The plane normal (`x_axis × y_axis`).
    pub fn normal(&self) -> Vector3 {
        self.x_axis.cross(&self.y_axis)
    }

    /// Map a sketch point to model space.
    pub fn to_model(&self, p: &Point2) -> Point3 {
        self.origin + self.x_axis * p.x + self.y_axis * p.y
    }

    /// Project a model-space point onto the plane, in sketch coordinates.
    pub fn to_sketch(&self, p: &Point3) -> Point2 {
        let d = p - self.origin;
        Point2::new(d.dot(&self.x_axis), d.dot(&self.y_axis))
    }
}

impl Default for SketchPlane {
    fn default() -> Self {
        Self::XY
    }
}

/// A planar sketch: entities plus the constraints on them.
///
/// Entities and constraints live in tables indexed by their ids; removing one leaves a hole so
/// every other id stays valid.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sketch {
    /// The plane the sketch is drawn on.
    pub plane: SketchPlane,
    entities: Vec<Option<Entity>>,
    constraints: Vec<Option<Constraint>>,
}

impl Sketch {
    /// An empty sketch on `plane`.
    pub fn new(plane: SketchPlane) -> Self {
        Self {
            plane,
            ..Self::default()
        }
    }

    // ----- entities -------------------------------------------------------------------

    /// Add an entity after checking that the points it references exist.
    pub fn add_entity(&mut self, entity: Entity) -> Result<EntityId, SketchError> {
        if let EntityKind::Spline { control_points, .. } = &entity.kind
            && control_points.len() < 2
        {
            return Err(SketchError::SplineTooShort);
        }
        for p in entity.kind.defining_points() {
            self.expect_point(p, entity.kind.name())?;
        }
        let id =
            EntityId(u32::try_from(self.entities.len()).expect("sketch entity count overflow"));
        self.entities.push(Some(entity));
        Ok(id)
    }

    fn push_kind(&mut self, kind: EntityKind) -> EntityId {
        self.add_entity(Entity::new(kind))
            .expect("helper builds entities from points it just created")
    }

    /// Add a point.
    pub fn add_point(&mut self, position: Point2) -> EntityId {
        self.push_kind(EntityKind::Point { position })
    }

    /// Add a line between two existing point entities.
    pub fn add_line(&mut self, start: EntityId, end: EntityId) -> Result<EntityId, SketchError> {
        self.add_entity(Entity::new(EntityKind::Line { start, end }))
    }

    /// Add a line and its two endpoints.
    pub fn add_line_between(&mut self, start: Point2, end: Point2) -> EntityId {
        let (s, e) = (self.add_point(start), self.add_point(end));
        self.push_kind(EntityKind::Line { start: s, end: e })
    }

    /// Add a circle and its centre point.
    pub fn add_circle(&mut self, center: Point2, radius: f64) -> EntityId {
        let c = self.add_point(center);
        self.push_kind(EntityKind::Circle { center: c, radius })
    }

    /// Add a counter-clockwise arc from `start` to `end` around `center`, creating the three
    /// points. `end` is kept as given; the solver pulls it onto the circle through `start`.
    pub fn add_arc(&mut self, center: Point2, start: Point2, end: Point2) -> EntityId {
        let (c, s, e) = (
            self.add_point(center),
            self.add_point(start),
            self.add_point(end),
        );
        self.push_kind(EntityKind::Arc {
            center: c,
            start: s,
            end: e,
        })
    }

    /// Add an ellipse and its centre point.
    pub fn add_ellipse(
        &mut self,
        center: Point2,
        major_radius: f64,
        minor_radius: f64,
        rotation: f64,
    ) -> EntityId {
        let c = self.add_point(center);
        self.push_kind(EntityKind::Ellipse {
            center: c,
            major_radius,
            minor_radius,
            rotation,
        })
    }

    /// Add a control-point spline and its control points.
    pub fn add_spline(
        &mut self,
        control_points: &[Point2],
        degree: u32,
    ) -> Result<EntityId, SketchError> {
        if control_points.len() < 2 {
            return Err(SketchError::SplineTooShort);
        }
        let control_points = control_points.iter().map(|p| self.add_point(*p)).collect();
        Ok(self.push_kind(EntityKind::Spline {
            control_points,
            degree,
        }))
    }

    /// Add connected lines through `points` that share their endpoints; with `closed` the last
    /// point connects back to the first. Returns the line ids.
    pub fn add_polyline(&mut self, points: &[Point2], closed: bool) -> Vec<EntityId> {
        let ids: Vec<EntityId> = points.iter().map(|p| self.add_point(*p)).collect();
        let mut lines: Vec<EntityId> = ids
            .windows(2)
            .map(|w| {
                self.push_kind(EntityKind::Line {
                    start: w[0],
                    end: w[1],
                })
            })
            .collect();
        if closed && ids.len() > 2 {
            lines.push(self.push_kind(EntityKind::Line {
                start: ids[ids.len() - 1],
                end: ids[0],
            }));
        }
        lines
    }

    /// Add an axis-aligned two-point rectangle the way Fusion 360 does: four lines sharing
    /// corners, with horizontal and vertical constraints. Returns `[bottom, right, top, left]`.
    pub fn add_rectangle(&mut self, corner: Point2, opposite: Point2) -> [EntityId; 4] {
        let (x0, x1) = (corner.x.min(opposite.x), corner.x.max(opposite.x));
        let (y0, y1) = (corner.y.min(opposite.y), corner.y.max(opposite.y));
        let pts = [
            Point2::new(x0, y0),
            Point2::new(x1, y0),
            Point2::new(x1, y1),
            Point2::new(x0, y1),
        ];
        let l = self.add_polyline(&pts, true);
        let lines = [l[0], l[1], l[2], l[3]];
        for c in [
            Constraint::Horizontal(lines[0]),
            Constraint::Vertical(lines[1]),
            Constraint::Horizontal(lines[2]),
            Constraint::Vertical(lines[3]),
        ] {
            self.add_constraint(c)
                .expect("rectangle constraints are valid");
        }
        lines
    }

    /// The entity with this id, if it exists.
    pub fn entity(&self, id: EntityId) -> Option<&Entity> {
        self.entities.get(id.index()).and_then(Option::as_ref)
    }

    /// Mutable access to an entity. Changing a curve's defining point ids is not validated;
    /// prefer the dedicated setters.
    pub fn entity_mut(&mut self, id: EntityId) -> Option<&mut Entity> {
        self.entities.get_mut(id.index()).and_then(Option::as_mut)
    }

    /// All live entities in id order.
    pub fn entities(&self) -> impl Iterator<Item = (EntityId, &Entity)> + '_ {
        self.entities
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.as_ref().map(|e| (EntityId(i as u32), e)))
    }

    /// One past the largest entity index ever allocated.
    pub fn entity_capacity(&self) -> usize {
        self.entities.len()
    }

    /// Number of live entities.
    pub fn entity_count(&self) -> usize {
        self.entities.iter().flatten().count()
    }

    /// The position of a point entity.
    pub fn point(&self, id: EntityId) -> Option<Point2> {
        match self.entity(id)?.kind {
            EntityKind::Point { position } => Some(position),
            _ => None,
        }
    }

    /// Move a point entity (no solve).
    pub fn set_point(&mut self, id: EntityId, position: Point2) -> Result<(), SketchError> {
        match self.entity_mut(id).map(|e| &mut e.kind) {
            Some(EntityKind::Point { position: p }) => {
                *p = position;
                Ok(())
            }
            Some(k) => Err(SketchError::WrongKind {
                context: "set_point",
                entity: id,
                found: k.name(),
                expected: "point",
            }),
            None => Err(SketchError::UnknownEntity(id)),
        }
    }

    /// Fix or unfix an entity (Fusion's Fix/Unfix).
    pub fn set_fixed(&mut self, id: EntityId, fixed: bool) -> Result<(), SketchError> {
        self.entity_mut(id)
            .ok_or(SketchError::UnknownEntity(id))?
            .fixed = fixed;
        Ok(())
    }

    /// Mark an entity as construction geometry or normal geometry.
    pub fn set_construction(
        &mut self,
        id: EntityId,
        construction: bool,
    ) -> Result<(), SketchError> {
        self.entity_mut(id)
            .ok_or(SketchError::UnknownEntity(id))?
            .construction = construction;
        Ok(())
    }

    /// Remove an entity, every entity defined on it, and every constraint that references any
    /// of them. Returns the removed entity ids.
    pub fn remove_entity(&mut self, id: EntityId) -> Result<Vec<EntityId>, SketchError> {
        if self.entity(id).is_none() {
            return Err(SketchError::UnknownEntity(id));
        }
        let mut removed = vec![id];
        // Curves never define other curves, so one level of dependants is enough.
        for (other, e) in self.entities() {
            if e.kind.defining_points().contains(&id) {
                removed.push(other);
            }
        }
        for r in &removed {
            self.entities[r.index()] = None;
        }
        for c in &mut self.constraints {
            if c.as_ref()
                .is_some_and(|c| c.entities().iter().any(|e| removed.contains(e)))
            {
                *c = None;
            }
        }
        Ok(removed)
    }

    // ----- constraints ----------------------------------------------------------------

    /// Add a constraint after checking that its entities exist and have supported kinds.
    pub fn add_constraint(&mut self, constraint: Constraint) -> Result<ConstraintId, SketchError> {
        self.validate(&constraint)?;
        let id = ConstraintId(
            u32::try_from(self.constraints.len()).expect("sketch constraint count overflow"),
        );
        self.constraints.push(Some(constraint));
        Ok(id)
    }

    /// The constraint with this id, if it exists.
    pub fn constraint(&self, id: ConstraintId) -> Option<&Constraint> {
        self.constraints.get(id.index()).and_then(Option::as_ref)
    }

    /// Replace a constraint's dimension value (e.g. after the user edits a dimension).
    pub fn set_dimension(
        &mut self,
        id: ConstraintId,
        value: crate::Dimension,
    ) -> Result<(), SketchError> {
        let c = self
            .constraints
            .get_mut(id.index())
            .and_then(Option::as_mut)
            .ok_or(SketchError::UnknownConstraint(id))?;
        *c.dimension_mut()
            .ok_or(SketchError::Unsupported("constraint has no dimension"))? = value;
        Ok(())
    }

    /// One past the largest constraint index ever allocated.
    pub fn constraint_capacity(&self) -> usize {
        self.constraints.len()
    }

    /// All live constraints in id order (which is creation order).
    pub fn constraints(&self) -> impl Iterator<Item = (ConstraintId, &Constraint)> + '_ {
        self.constraints
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.as_ref().map(|c| (ConstraintId(i as u32), c)))
    }

    /// Remove a constraint.
    pub fn remove_constraint(&mut self, id: ConstraintId) -> Result<Constraint, SketchError> {
        self.constraints
            .get_mut(id.index())
            .and_then(Option::take)
            .ok_or(SketchError::UnknownConstraint(id))
    }

    // ----- validation -----------------------------------------------------------------

    fn kind(&self, id: EntityId) -> Result<&EntityKind, SketchError> {
        self.entity(id)
            .map(|e| &e.kind)
            .ok_or(SketchError::UnknownEntity(id))
    }

    fn expect(
        &self,
        id: EntityId,
        context: &'static str,
        expected: &'static str,
        ok: fn(&EntityKind) -> bool,
    ) -> Result<&EntityKind, SketchError> {
        let k = self.kind(id)?;
        if ok(k) {
            Ok(k)
        } else {
            Err(SketchError::WrongKind {
                context,
                entity: id,
                found: k.name(),
                expected,
            })
        }
    }

    fn expect_point(&self, id: EntityId, context: &'static str) -> Result<(), SketchError> {
        self.expect(id, context, "point", EntityKind::is_point)
            .map(|_| ())
    }

    fn expect_line(&self, id: EntityId, context: &'static str) -> Result<(), SketchError> {
        self.expect(id, context, "line", |k| {
            matches!(k, EntityKind::Line { .. })
        })
        .map(|_| ())
    }

    fn expect_round(&self, id: EntityId, context: &'static str) -> Result<(), SketchError> {
        self.expect(id, context, "circle or arc", is_round)
            .map(|_| ())
    }

    pub(crate) fn validate(&self, c: &Constraint) -> Result<(), SketchError> {
        use Constraint::*;
        let name = c.name();
        for e in c.entities() {
            self.kind(e)?;
        }
        let distinct = |a: &EntityId, b: &EntityId| {
            if a == b {
                Err(SketchError::SameEntity(name))
            } else {
                Ok(())
            }
        };
        match c {
            Coincident(a, b) => {
                distinct(a, b)?;
                let (ka, kb) = (self.kind(*a)?, self.kind(*b)?);
                let (p, curve) = match (ka.is_point(), kb.is_point()) {
                    (true, true) => return Ok(()),
                    (true, false) => (*a, *b),
                    (false, true) => (*b, *a),
                    (false, false) => return self.expect_point(*a, name),
                };
                let curve_kind = self.kind(curve)?;
                if matches!(curve_kind, EntityKind::Spline { .. }) {
                    return Err(SketchError::Unsupported(
                        "point-on-spline is not supported; constrain to a control point",
                    ));
                }
                if curve_kind.defining_points().contains(&p) {
                    return Err(SketchError::Unsupported(
                        "a curve's own defining point is already on it or its centre",
                    ));
                }
                Ok(())
            }
            Collinear(a, b) | Parallel(a, b) | Perpendicular(a, b) | Angle { a, b, .. } => {
                distinct(a, b)?;
                self.expect_line(*a, name)?;
                self.expect_line(*b, name)
            }
            Concentric(a, b) => {
                distinct(a, b)?;
                for e in [a, b] {
                    self.expect(*e, name, "circle, arc or ellipse", has_center)?;
                }
                Ok(())
            }
            Midpoint { point, curve } => {
                self.expect_point(*point, name)?;
                self.expect(*curve, name, "line or arc", |k| {
                    matches!(k, EntityKind::Line { .. } | EntityKind::Arc { .. })
                })?;
                if self.kind(*curve)?.defining_points().contains(point) {
                    return Err(SketchError::Unsupported(
                        "a curve's endpoint cannot be its midpoint",
                    ));
                }
                Ok(())
            }
            Horizontal(l) | Vertical(l) => self.expect_line(*l, name),
            HorizontalPoints(a, b)
            | VerticalPoints(a, b)
            | HorizontalDistance { a, b, .. }
            | VerticalDistance { a, b, .. } => {
                distinct(a, b)?;
                self.expect_point(*a, name)?;
                self.expect_point(*b, name)
            }
            Tangent(a, b) | Curvature(a, b) => {
                distinct(a, b)?;
                for e in [a, b] {
                    self.expect(*e, name, "curve", EntityKind::is_curve)?;
                }
                let (ka, kb) = (self.kind(*a)?, self.kind(*b)?);
                let is_line = |k: &EntityKind| matches!(k, EntityKind::Line { .. });
                let is_ellipse = |k: &EntityKind| matches!(k, EntityKind::Ellipse { .. });
                let is_spline = |k: &EntityKind| matches!(k, EntityKind::Spline { .. });
                let open = |k: &EntityKind| {
                    matches!(
                        k,
                        EntityKind::Line { .. }
                            | EntityKind::Arc { .. }
                            | EntityKind::Spline { .. }
                    )
                };
                let ok = if matches!(c, Tangent(..)) {
                    // Analytic cases, or G1 at a shared endpoint of two open curves.
                    (is_line(ka) && (is_round(kb) || is_ellipse(kb)))
                        || (is_line(kb) && (is_round(ka) || is_ellipse(ka)))
                        || (is_round(ka) && is_round(kb))
                        || (open(ka) && open(kb) && (is_spline(ka) || is_spline(kb)))
                } else {
                    open(ka) && open(kb) && (is_spline(ka) || is_spline(kb))
                };
                if ok {
                    Ok(())
                } else if matches!(c, Tangent(..)) {
                    Err(SketchError::Unsupported(
                        "tangent needs a line or circle/arc with a circle, arc or ellipse, or a \
                         spline with a line, arc or spline sharing an endpoint",
                    ))
                } else {
                    Err(SketchError::Unsupported(
                        "curvature needs a spline and a line, arc or spline sharing an endpoint",
                    ))
                }
            }
            Equal(a, b) => {
                distinct(a, b)?;
                let (ka, kb) = (self.kind(*a)?, self.kind(*b)?);
                let ok = matches!(
                    (ka, kb),
                    (EntityKind::Line { .. }, EntityKind::Line { .. })
                        | (EntityKind::Ellipse { .. }, EntityKind::Ellipse { .. })
                ) || (is_round(ka) && is_round(kb));
                if ok {
                    Ok(())
                } else {
                    Err(SketchError::Unsupported(
                        "equal needs two lines, two circles/arcs or two ellipses",
                    ))
                }
            }
            Symmetric { a, b, axis } => {
                distinct(a, b)?;
                self.expect_line(*axis, name)?;
                if a == axis || b == axis {
                    return Err(SketchError::SameEntity(name));
                }
                let (ka, kb) = (self.kind(*a)?, self.kind(*b)?);
                let ok = (ka.is_point() && kb.is_point())
                    || matches!((ka, kb), (EntityKind::Line { .. }, EntityKind::Line { .. }))
                    || (is_round(ka) && is_round(kb));
                if ok {
                    Ok(())
                } else {
                    Err(SketchError::Unsupported(
                        "symmetric needs two points, two lines or two circles/arcs",
                    ))
                }
            }
            Distance { a, b, .. } => {
                distinct(a, b)?;
                let (ka, kb) = (self.kind(*a)?, self.kind(*b)?);
                let is_line = |k: &EntityKind| matches!(k, EntityKind::Line { .. });
                let ok = (ka.is_point() || is_line(ka)) && (kb.is_point() || is_line(kb));
                if ok {
                    Ok(())
                } else {
                    Err(SketchError::Unsupported(
                        "distance needs points or lines (point–point, point–line, line–line)",
                    ))
                }
            }
            Length { line, .. } => self.expect_line(*line, name),
            Radius { curve, .. } | Diameter { curve, .. } => self.expect_round(*curve, name),
        }
    }
}

fn is_round(k: &EntityKind) -> bool {
    matches!(k, EntityKind::Circle { .. } | EntityKind::Arc { .. })
}

fn has_center(k: &EntityKind) -> bool {
    matches!(
        k,
        EntityKind::Circle { .. } | EntityKind::Arc { .. } | EntityKind::Ellipse { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_across_removal() {
        let mut s = Sketch::default();
        let a = s.add_point(Point2::origin());
        let line = s.add_line_between(Point2::new(1.0, 0.0), Point2::new(2.0, 0.0));
        let c = s.add_circle(Point2::new(5.0, 5.0), 1.0);
        s.remove_entity(line).unwrap();
        assert!(s.entity(line).is_none());
        assert!(s.entity(a).is_some());
        assert!(s.entity(c).is_some());
        let d = s.add_point(Point2::origin());
        assert_ne!(d, line);
    }

    #[test]
    fn removing_a_point_cascades_to_curves_and_constraints() {
        let mut s = Sketch::default();
        let [bottom, right, ..] = s.add_rectangle(Point2::origin(), Point2::new(2.0, 1.0));
        let EntityKind::Line { start, .. } = s.entity(bottom).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(s.constraints().count(), 4);
        let removed = s.remove_entity(start).unwrap();
        assert!(removed.contains(&bottom));
        assert!(!removed.contains(&right));
        // Horizontal(bottom) and Vertical(left) are gone.
        assert_eq!(s.constraints().count(), 2);
    }

    #[test]
    fn constraint_validation_rejects_bad_kinds() {
        let mut s = Sketch::default();
        let p = s.add_point(Point2::origin());
        let l = s.add_line_between(Point2::origin(), Point2::new(1.0, 0.0));
        let c = s.add_circle(Point2::origin(), 1.0);
        assert!(matches!(
            s.add_constraint(Constraint::Horizontal(p)),
            Err(SketchError::WrongKind { .. })
        ));
        assert!(s.add_constraint(Constraint::Coincident(p, l)).is_ok());
        assert!(s.add_constraint(Constraint::Coincident(c, p)).is_ok());
        assert!(matches!(
            s.add_constraint(Constraint::Parallel(l, l)),
            Err(SketchError::SameEntity(_))
        ));
        assert!(s.add_constraint(Constraint::Equal(l, c)).is_err());
        assert!(matches!(
            s.add_constraint(Constraint::Coincident(p, EntityId(99))),
            Err(SketchError::UnknownEntity(_))
        ));
    }

    #[test]
    fn plane_round_trips_points() {
        let plane = SketchPlane::new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 1.0, 1.0),
        )
        .unwrap();
        let p = Point2::new(3.0, -4.0);
        let q = plane.to_sketch(&plane.to_model(&p));
        assert!((p - q).norm() < 1e-12);
        assert!((plane.normal() - Vector3::new(1.0, 0.0, 0.0)).norm() < 1e-12);
    }
}
