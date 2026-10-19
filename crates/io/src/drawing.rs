//! `Drawing2d`: neutral 2D geometry for sketch import/export (DXF, later SVG).
//!
//! Coordinates are millimetres in the drawing's XY plane. The `sketch` crate (or `model`,
//! when inserting into a sketch on a chosen plane) converts these into sketch entities.

use c360_core_math::Point2;

/// One vertex of a polyline with the DXF bulge to the next vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PolyVertex {
    /// Position.
    pub point: Point2,
    /// Tangent of a quarter of the included angle of the arc to the next vertex; 0 for a
    /// straight segment, positive for counter-clockwise.
    pub bulge: f64,
}

/// A 2D B-spline (DXF `SPLINE`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Spline2d {
    /// Degree.
    pub degree: u32,
    /// Control points.
    pub control_points: Vec<Point2>,
    /// Weights, one per control point, or empty for a non-rational spline.
    pub weights: Vec<f64>,
    /// Full knot vector (with repeats), length `control_points.len() + degree + 1`.
    pub knots: Vec<f64>,
    /// Fit points, when the source defined the spline by them.
    pub fit_points: Vec<Point2>,
    /// Closed (periodic) spline.
    pub closed: bool,
}

/// 2D geometry.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve2d {
    /// Straight segment.
    Line {
        /// Start.
        start: Point2,
        /// End.
        end: Point2,
    },
    /// Full circle.
    Circle {
        /// Centre.
        center: Point2,
        /// Radius.
        radius: f64,
    },
    /// Counter-clockwise arc from `start_angle` to `end_angle` (radians from +X).
    Arc {
        /// Centre.
        center: Point2,
        /// Radius.
        radius: f64,
        /// Start angle.
        start_angle: f64,
        /// End angle.
        end_angle: f64,
    },
    /// Ellipse or elliptical arc (DXF `ELLIPSE`), parameters in radians.
    Ellipse {
        /// Centre.
        center: Point2,
        /// Major axis end point relative to the centre.
        major_axis: Point2,
        /// Minor/major axis length ratio, in (0, 1].
        ratio: f64,
        /// Start parameter.
        start_param: f64,
        /// End parameter (`2π` for a full ellipse when start is 0).
        end_param: f64,
    },
    /// Polyline with optional arc segments.
    Polyline {
        /// Vertices.
        vertices: Vec<PolyVertex>,
        /// Whether the last vertex connects back to the first.
        closed: bool,
    },
    /// B-spline.
    Spline(Spline2d),
}

/// A 2D entity on a layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity2d {
    /// Layer name (`"0"` is DXF's default layer).
    pub layer: String,
    /// Geometry.
    pub curve: Curve2d,
}

/// A 2D drawing: a list of entities.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Drawing2d {
    /// Drawing name.
    pub name: String,
    /// Entities in file order.
    pub entities: Vec<Entity2d>,
}

impl Drawing2d {
    /// Distinct layer names in first-use order.
    pub fn layers(&self) -> Vec<&str> {
        let mut layers: Vec<&str> = Vec::new();
        for e in &self.entities {
            if !layers.contains(&e.layer.as_str()) {
                layers.push(&e.layer);
            }
        }
        layers
    }
}
