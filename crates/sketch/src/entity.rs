//! Sketch entities: points and the curves defined on them.

use c360_core_math::Point2;

/// Stable id of an entity in a [`Sketch`](crate::Sketch). Ids are never reused, so a deleted
/// entity's id stays invalid instead of silently referring to a newer entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub u32);

impl EntityId {
    /// Index of the entity in the sketch's entity table.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// The geometric definition of an entity.
///
/// Curves reference their defining points by id, so connected curves share a point entity
/// (as Fusion 360 does when you draw a polyline) and constraints can address those points.
/// Scalars that are not points (radii, ellipse axes and rotation) are stored inline and are
/// unknowns of the solver too.
#[derive(Debug, Clone, PartialEq)]
pub enum EntityKind {
    /// A point.
    Point {
        /// Position in sketch coordinates.
        position: Point2,
    },
    /// A line segment between two point entities.
    Line {
        /// Start point entity.
        start: EntityId,
        /// End point entity.
        end: EntityId,
    },
    /// A full circle.
    Circle {
        /// Centre point entity.
        center: EntityId,
        /// Radius in sketch units.
        radius: f64,
    },
    /// A circular arc running counter-clockwise from `start` to `end` around `center`.
    ///
    /// The radius is `|start - center|`; the solver keeps `end` on the same circle.
    Arc {
        /// Centre point entity.
        center: EntityId,
        /// Start point entity (the arc runs counter-clockwise from here).
        start: EntityId,
        /// End point entity.
        end: EntityId,
    },
    /// A full ellipse.
    Ellipse {
        /// Centre point entity.
        center: EntityId,
        /// Semi-axis along the ellipse's local x axis.
        major_radius: f64,
        /// Semi-axis along the ellipse's local y axis.
        minor_radius: f64,
        /// Angle of the local x axis from the sketch x axis, in radians.
        rotation: f64,
    },
    /// A clamped, uniform, non-rational B-spline through its control point entities.
    ///
    /// The curve starts at the first and ends at the last control point.
    Spline {
        /// Control point entities, at least two.
        control_points: Vec<EntityId>,
        /// Polynomial degree (clamped to `control_points.len() - 1`).
        degree: u32,
    },
}

impl EntityKind {
    /// The point entities this entity is defined by (empty for a point).
    pub fn defining_points(&self) -> Vec<EntityId> {
        match self {
            Self::Point { .. } => Vec::new(),
            Self::Line { start, end } => vec![*start, *end],
            Self::Circle { center, .. } | Self::Ellipse { center, .. } => vec![*center],
            Self::Arc { center, start, end } => vec![*center, *start, *end],
            Self::Spline { control_points, .. } => control_points.clone(),
        }
    }

    /// Whether this is a point.
    pub fn is_point(&self) -> bool {
        matches!(self, Self::Point { .. })
    }

    /// Whether this is a curve that can bound a profile.
    pub fn is_curve(&self) -> bool {
        !self.is_point()
    }

    /// A short name of the kind, for messages.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Point { .. } => "point",
            Self::Line { .. } => "line",
            Self::Circle { .. } => "circle",
            Self::Arc { .. } => "arc",
            Self::Ellipse { .. } => "ellipse",
            Self::Spline { .. } => "spline",
        }
    }
}

/// An entity in a sketch: its geometry plus the flags Fusion 360 shows on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    /// Geometry of the entity.
    pub kind: EntityKind,
    /// Construction geometry is solved like any other but never bounds a profile.
    pub construction: bool,
    /// A fixed entity (Fusion's "Fix") is not moved by the solver. Fixing a curve also fixes
    /// its defining points.
    pub fixed: bool,
}

impl Entity {
    /// A normal (non-construction, unfixed) entity.
    pub fn new(kind: EntityKind) -> Self {
        Self {
            kind,
            construction: false,
            fixed: false,
        }
    }
}
