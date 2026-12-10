//! Geometric and dimensional constraints, matching Fusion 360's sketch constraint set.

use crate::entity::EntityId;

/// Stable id of a constraint in a [`Sketch`](crate::Sketch). Ids are never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConstraintId(pub u32);

impl ConstraintId {
    /// Index of the constraint in the sketch's constraint table.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// The value of a driving dimension: a number, or an expression resolved at solve time.
///
/// Lengths are in sketch units (mm) and angles in radians. Expressions (`"width / 2"`, a user
/// parameter name, ...) are passed verbatim to a [`ParameterResolver`]; evaluating them is the
/// document's job (`c360-model`), not the sketcher's.
#[derive(Debug, Clone, PartialEq)]
pub enum Dimension {
    /// A literal value.
    Value(f64),
    /// An expression or parameter name resolved by a [`ParameterResolver`].
    Expression(String),
}

impl From<f64> for Dimension {
    fn from(v: f64) -> Self {
        Self::Value(v)
    }
}

impl From<&str> for Dimension {
    fn from(s: &str) -> Self {
        Self::Expression(s.to_owned())
    }
}

/// Resolves [`Dimension::Expression`]s to numbers. Closures `Fn(&str) -> Option<f64>`
/// implement it.
pub trait ParameterResolver {
    /// The value of `expression`, or `None` if it cannot be evaluated.
    fn resolve(&self, expression: &str) -> Option<f64>;
}

impl<F: Fn(&str) -> Option<f64>> ParameterResolver for F {
    fn resolve(&self, expression: &str) -> Option<f64> {
        self(expression)
    }
}

/// A resolver that knows no parameters; every expression fails to resolve.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoParameters;

impl ParameterResolver for NoParameters {
    fn resolve(&self, _expression: &str) -> Option<f64> {
        None
    }
}

/// A constraint between sketch entities.
///
/// "Curve" below means line, circle, arc, ellipse or spline unless a variant says otherwise.
/// [`Sketch::add_constraint`](crate::Sketch::add_constraint) rejects unsupported entity
/// combinations.
#[derive(Debug, Clone, PartialEq)]
pub enum Constraint {
    /// Two points coincide, or a point lies on a line, circle, arc or ellipse.
    Coincident(EntityId, EntityId),
    /// Two lines lie on the same infinite line.
    Collinear(EntityId, EntityId),
    /// Two circles, arcs or ellipses share a centre.
    Concentric(EntityId, EntityId),
    /// A point sits at the middle of a line or arc.
    Midpoint {
        /// The point.
        point: EntityId,
        /// The line or arc.
        curve: EntityId,
    },
    /// Two lines are parallel.
    Parallel(EntityId, EntityId),
    /// Two lines are perpendicular.
    Perpendicular(EntityId, EntityId),
    /// A line is parallel to the sketch x axis.
    Horizontal(EntityId),
    /// A line is parallel to the sketch y axis.
    Vertical(EntityId),
    /// Two points lie on the same horizontal line.
    HorizontalPoints(EntityId, EntityId),
    /// Two points lie on the same vertical line.
    VerticalPoints(EntityId, EntityId),
    /// Two curves are tangent: line–circle/arc/ellipse, circle/arc–circle/arc, or any two
    /// curves that share an endpoint (G1 at the joint).
    Tangent(EntityId, EntityId),
    /// Two lines have equal length, two circles/arcs equal radius, or two ellipses equal
    /// axes.
    Equal(EntityId, EntityId),
    /// `a` and `b` are mirror images about the line `axis`: two points, two lines or two
    /// circles/arcs.
    Symmetric {
        /// First entity.
        a: EntityId,
        /// Second entity.
        b: EntityId,
        /// Mirror line.
        axis: EntityId,
    },
    /// Curvature continuity (G2, Fusion's "Curvature" constraint) between two curves that
    /// share an endpoint: tangent there and with equal curvature.
    Curvature(EntityId, EntityId),
    /// Distance between two points, a point and a line, or two parallel lines.
    Distance {
        /// First entity.
        a: EntityId,
        /// Second entity.
        b: EntityId,
        /// The distance.
        value: Dimension,
    },
    /// Length of a line.
    Length {
        /// The line.
        line: EntityId,
        /// The length.
        value: Dimension,
    },
    /// Horizontal (x) distance between two points.
    HorizontalDistance {
        /// First point.
        a: EntityId,
        /// Second point.
        b: EntityId,
        /// The distance (unsigned; the current side is kept).
        value: Dimension,
    },
    /// Vertical (y) distance between two points.
    VerticalDistance {
        /// First point.
        a: EntityId,
        /// Second point.
        b: EntityId,
        /// The distance (unsigned; the current side is kept).
        value: Dimension,
    },
    /// Radius of a circle or arc.
    Radius {
        /// The circle or arc.
        curve: EntityId,
        /// The radius.
        value: Dimension,
    },
    /// Diameter of a circle or arc.
    Diameter {
        /// The circle or arc.
        curve: EntityId,
        /// The diameter.
        value: Dimension,
    },
    /// Angle between two lines, in radians. The quadrant closest to the current geometry
    /// is kept.
    Angle {
        /// First line.
        a: EntityId,
        /// Second line.
        b: EntityId,
        /// The angle in radians.
        value: Dimension,
    },
}

impl Constraint {
    /// Every entity the constraint references.
    pub fn entities(&self) -> Vec<EntityId> {
        use Constraint::*;
        match self {
            Coincident(a, b)
            | Collinear(a, b)
            | Concentric(a, b)
            | Parallel(a, b)
            | Perpendicular(a, b)
            | HorizontalPoints(a, b)
            | VerticalPoints(a, b)
            | Tangent(a, b)
            | Equal(a, b)
            | Curvature(a, b)
            | Distance { a, b, .. }
            | HorizontalDistance { a, b, .. }
            | VerticalDistance { a, b, .. }
            | Angle { a, b, .. } => vec![*a, *b],
            Midpoint { point, curve } => vec![*point, *curve],
            Horizontal(a) | Vertical(a) => vec![*a],
            Symmetric { a, b, axis } => vec![*a, *b, *axis],
            Length { line, .. } => vec![*line],
            Radius { curve, .. } | Diameter { curve, .. } => vec![*curve],
        }
    }

    /// The dimension value, for dimensional constraints.
    pub fn dimension(&self) -> Option<&Dimension> {
        use Constraint::*;
        match self {
            Distance { value, .. }
            | Length { value, .. }
            | HorizontalDistance { value, .. }
            | VerticalDistance { value, .. }
            | Radius { value, .. }
            | Diameter { value, .. }
            | Angle { value, .. } => Some(value),
            _ => None,
        }
    }

    /// Mutable access to the dimension value, for editing a dimension in place.
    pub fn dimension_mut(&mut self) -> Option<&mut Dimension> {
        use Constraint::*;
        match self {
            Distance { value, .. }
            | Length { value, .. }
            | HorizontalDistance { value, .. }
            | VerticalDistance { value, .. }
            | Radius { value, .. }
            | Diameter { value, .. }
            | Angle { value, .. } => Some(value),
            _ => None,
        }
    }

    /// A short name of the constraint kind, for messages.
    pub fn name(&self) -> &'static str {
        use Constraint::*;
        match self {
            Coincident(..) => "coincident",
            Collinear(..) => "collinear",
            Concentric(..) => "concentric",
            Midpoint { .. } => "midpoint",
            Parallel(..) => "parallel",
            Perpendicular(..) => "perpendicular",
            Horizontal(..) | HorizontalPoints(..) => "horizontal",
            Vertical(..) | VerticalPoints(..) => "vertical",
            Tangent(..) => "tangent",
            Equal(..) => "equal",
            Symmetric { .. } => "symmetric",
            Curvature(..) => "curvature",
            Distance { .. } => "distance",
            Length { .. } => "length",
            HorizontalDistance { .. } => "horizontal distance",
            VerticalDistance { .. } => "vertical distance",
            Radius { .. } => "radius",
            Diameter { .. } => "diameter",
            Angle { .. } => "angle",
        }
    }
}
