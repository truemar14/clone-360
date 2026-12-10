//! Planar profiles: the closed 2D regions that extrude and revolve sweep.
//!
//! `c360-model` builds profiles from sketches; the kernel never sees sketch constraints.
//! Coordinates are in the XY plane of [`Profile::plane`].

use std::f64::consts::TAU;

use c360_core_math::{Frame3, Point2, Point3, UnitVector2, Vector2};
use c360_geometry::{Circle2, Curve2};

use crate::SourceTag;

/// One curve of a profile loop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProfileSegment {
    /// A straight segment.
    Line {
        /// Start point.
        start: Point2,
        /// End point.
        end: Point2,
    },
    /// A circular arc from `start_angle` (measured from the circle's `x_axis`) turning by
    /// `sweep` radians (positive is counter-clockwise); `sweep = ±2π` is a full circle.
    Arc {
        /// The supporting circle.
        circle: Circle2,
        /// Angle of the start point.
        start_angle: f64,
        /// Signed angular extent, `0 < |sweep| ≤ 2π`.
        sweep: f64,
    },
}

impl ProfileSegment {
    /// The point at fraction `s ∈ [0, 1]` along the segment.
    pub fn point_at(&self, s: f64) -> Point2 {
        match self {
            Self::Line { start, end } => start + (end - start) * s,
            Self::Arc {
                circle,
                start_angle,
                sweep,
            } => circle.point_at(start_angle + sweep * s),
        }
    }

    /// Start point.
    pub fn start(&self) -> Point2 {
        match self {
            Self::Line { start, .. } => *start,
            Self::Arc { .. } => self.point_at(0.0),
        }
    }

    /// End point.
    pub fn end(&self) -> Point2 {
        match self {
            Self::Line { end, .. } => *end,
            Self::Arc { .. } => self.point_at(1.0),
        }
    }

    /// The same segment traversed the other way.
    pub fn reversed(&self) -> Self {
        match *self {
            Self::Line { start, end } => Self::Line {
                start: end,
                end: start,
            },
            Self::Arc {
                circle,
                start_angle,
                sweep,
            } => Self::Arc {
                circle,
                start_angle: start_angle + sweep,
                sweep: -sweep,
            },
        }
    }

    /// Whether this is a full circle.
    pub fn is_closed(&self) -> bool {
        matches!(self, Self::Arc { sweep, .. } if sweep.abs() >= TAU - 1e-12)
    }
}

/// A profile curve with the id of the sketch entity it came from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfileCurve {
    /// Geometry.
    pub segment: ProfileSegment,
    /// Echoed back in shape history.
    pub source: SourceTag,
}

/// A connected planar region: one outer loop and any number of holes. Loop orientation
/// does not matter; the kernel normalises it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Region {
    /// Outer boundary, a closed chain of curves.
    pub outer: Vec<ProfileCurve>,
    /// Holes, each a closed chain inside `outer`.
    pub holes: Vec<Vec<ProfileCurve>>,
}

/// A planar profile: regions in the XY plane of `plane`.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// The sketch plane; profile coordinates are its local x and y.
    pub plane: Frame3,
    /// Disjoint regions.
    pub regions: Vec<Region>,
}

impl Profile {
    /// A closed polygon through `points` as a single region. Source tags are the segment
    /// indices.
    pub fn polygon(plane: Frame3, points: &[Point2]) -> Self {
        Self {
            plane,
            regions: vec![Region {
                outer: polygon_loop(points, 0),
                holes: Vec::new(),
            }],
        }
    }

    /// An axis-aligned rectangle with corners `min` and `max`.
    pub fn rectangle(plane: Frame3, min: Point2, max: Point2) -> Self {
        Self::polygon(
            plane,
            &[
                min,
                Point2::new(max.x, min.y),
                max,
                Point2::new(min.x, max.y),
            ],
        )
    }

    /// A full circle as a single region.
    pub fn circle(plane: Frame3, center: Point2, radius: f64) -> Self {
        Self {
            plane,
            regions: vec![Region {
                outer: vec![circle_curve(center, radius, 0)],
                holes: Vec::new(),
            }],
        }
    }

    /// Add a polygonal hole to the last region. Source tags continue after the region's
    /// existing curves.
    pub fn with_polygon_hole(mut self, points: &[Point2]) -> Self {
        if let Some(r) = self.regions.last_mut() {
            let next = r.outer.len() + r.holes.iter().map(Vec::len).sum::<usize>();
            r.holes.push(polygon_loop(points, next as u64));
        }
        self
    }

    /// Add a circular hole to the last region.
    pub fn with_circle_hole(mut self, center: Point2, radius: f64) -> Self {
        if let Some(r) = self.regions.last_mut() {
            let next = r.outer.len() + r.holes.iter().map(Vec::len).sum::<usize>();
            r.holes
                .push(vec![circle_curve(center, radius, next as u64)]);
        }
        self
    }

    /// Model-space position of a profile point.
    pub fn to_world(&self, p: &Point2) -> Point3 {
        self.plane.to_world(&Point3::new(p.x, p.y, 0.0))
    }
}

fn polygon_loop(points: &[Point2], first_tag: u64) -> Vec<ProfileCurve> {
    (0..points.len())
        .map(|i| ProfileCurve {
            segment: ProfileSegment::Line {
                start: points[i],
                end: points[(i + 1) % points.len()],
            },
            source: SourceTag(first_tag + i as u64),
        })
        .collect()
}

fn circle_curve(center: Point2, radius: f64, tag: u64) -> ProfileCurve {
    ProfileCurve {
        segment: ProfileSegment::Arc {
            circle: Circle2 {
                center,
                radius,
                x_axis: UnitVector2::new_unchecked(Vector2::x()),
            },
            start_angle: 0.0,
            sweep: TAU,
        },
        source: SourceTag(tag),
    }
}
