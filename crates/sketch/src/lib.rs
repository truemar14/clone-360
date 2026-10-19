//! Sketch: 2D entities on a plane, geometric/dimensional constraints, and the solver API.
//!
//! A sketch owns points, lines, arcs, circles and splines in its own 2D coordinate
//! system, plus constraints between them (coincident, horizontal, parallel, tangent,
//! distance, angle, ...). The [`ConstraintSolver`] trait moves entities until the
//! constraints hold; closed regions found in a solved sketch become profiles for `kernel`.
//!
//! # API direction
//!
//! - Entities and constraints are addressed by ids, mirroring `topology`.
//! - The solver is a trait so a numeric (Newton/Levenberg–Marquardt) solver and, later, a
//!   graph-decomposition solver can coexist; it reports degrees of freedom so the UI can
//!   colour under/fully/over-constrained geometry.
//! - Projection of model edges into a sketch is done by `model`, not here.

use c360_core_math::Point2;

/// Index of an entity inside a [`Sketch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntityId(pub u32);

/// A 2D sketch entity.
#[derive(Debug, Clone, PartialEq)]
pub enum Entity {
    /// A free point.
    Point(Point2),
    /// A line between two point entities.
    Line {
        /// Start point entity.
        start: EntityId,
        /// End point entity.
        end: EntityId,
    },
    /// A circle given by a centre point entity and radius.
    Circle {
        /// Centre point entity.
        center: EntityId,
        /// Radius in sketch units.
        radius: f64,
    },
}

/// A constraint between sketch entities.
#[derive(Debug, Clone, PartialEq)]
pub enum Constraint {
    /// Two points occupy the same location.
    Coincident(EntityId, EntityId),
    /// A line is parallel to the sketch X axis.
    Horizontal(EntityId),
    /// A line is parallel to the sketch Y axis.
    Vertical(EntityId),
    /// The distance between two points equals the value.
    Distance(EntityId, EntityId, f64),
}

/// A planar sketch: entities plus the constraints on them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sketch {
    /// Entities, indexed by [`EntityId`].
    pub entities: Vec<Entity>,
    /// Constraints over `entities`.
    pub constraints: Vec<Constraint>,
}

impl Sketch {
    /// Add an entity and return its id.
    pub fn add(&mut self, entity: Entity) -> EntityId {
        let id =
            EntityId(u32::try_from(self.entities.len()).expect("sketch entity count overflow"));
        self.entities.push(entity);
        id
    }
}

/// Outcome of a solve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolveStatus {
    /// All constraints satisfied; `dof` degrees of freedom remain.
    Solved {
        /// Remaining degrees of freedom (0 = fully constrained).
        dof: u32,
    },
    /// Constraints are contradictory or redundant.
    OverConstrained,
    /// The solver did not converge.
    Failed,
}

/// Moves sketch entities so constraints are satisfied.
pub trait ConstraintSolver: std::fmt::Debug {
    /// Solve in place, keeping entities as close to their current positions as possible.
    fn solve(&self, sketch: &mut Sketch) -> SolveStatus;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_returns_sequential_ids() {
        let mut sketch = Sketch::default();
        let a = sketch.add(Entity::Point(Point2::origin()));
        let b = sketch.add(Entity::Point(Point2::new(1.0, 0.0)));
        let line = sketch.add(Entity::Line { start: a, end: b });
        assert_eq!(line, EntityId(2));
    }
}
