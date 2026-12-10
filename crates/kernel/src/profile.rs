//! Planar profiles: the closed 2D regions that extrude and revolve sweep.
//!
//! `c360-model` builds profiles from sketches; the kernel never sees sketch constraints.
//! Coordinates are in the XY plane of [`Profile::plane`].

use std::f64::consts::TAU;

use c360_core_math::{Frame3, Point2, Point3, Tolerance, UnitVector2, Vector2};
use c360_geometry::{Circle2, Curve2};

use crate::{KernelError, SourceTag};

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

    /// The same segment with any arc's angles measured from +X (`x_axis` reset), which is
    /// what the sweep code assumes.
    pub(crate) fn canonical(&self) -> Self {
        match *self {
            Self::Arc {
                circle,
                start_angle,
                sweep,
            } => Self::Arc {
                circle: Circle2 {
                    x_axis: UnitVector2::new_unchecked(Vector2::x()),
                    ..circle
                },
                start_angle: start_angle + circle.x_axis.y.atan2(circle.x_axis.x),
                sweep,
            },
            line => line,
        }
    }

    /// Whether this is a full circle.
    pub fn is_closed(&self) -> bool {
        matches!(self, Self::Arc { sweep, .. } if sweep.abs() >= TAU - 1e-12)
    }

    pub(crate) fn polyline(&self, out: &mut Vec<Point2>) {
        let n = match self {
            Self::Line { .. } => 1,
            Self::Arc { sweep, .. } => ((sweep.abs() / TAU * 32.0).ceil() as usize).max(2),
        };
        for i in 0..n {
            out.push(self.point_at(i as f64 / n as f64));
        }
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

/// A validated region with loops oriented for sweeping: outer counter-clockwise about
/// `+z` of the given orientation, holes clockwise.
#[derive(Debug, Clone)]
pub(crate) struct OrientedRegion {
    /// Outer loop first, then holes.
    pub loops: Vec<Vec<ProfileCurve>>,
}

/// Check closure, degeneracy, self-intersection and nesting, and orient every loop so
/// the region lies to its left in coordinates where `flip` mirrors y.
pub(crate) fn orient_regions(
    profile: &Profile,
    flip: bool,
    tol: &Tolerance,
) -> Result<Vec<OrientedRegion>, KernelError> {
    let invalid = |m: String| Err(KernelError::InvalidInput(m));
    if profile.regions.is_empty() {
        return invalid("profile has no regions".into());
    }
    let mut out = Vec::new();
    let mut all_polys: Vec<Vec<Point2>> = Vec::new();
    for (ri, region) in profile.regions.iter().enumerate() {
        let mut loops = Vec::new();
        for (li, lp) in std::iter::once(&region.outer)
            .chain(&region.holes)
            .enumerate()
        {
            if lp.is_empty() {
                return invalid(format!("region {ri} loop {li} is empty"));
            }
            let lp: Vec<ProfileCurve> = lp
                .iter()
                .map(|c| ProfileCurve {
                    segment: c.segment.canonical(),
                    source: c.source,
                })
                .collect();
            for (k, c) in lp.iter().enumerate() {
                validate_segment(&c.segment, tol).map_err(|m| {
                    KernelError::InvalidInput(format!("region {ri} loop {li}: {m}"))
                })?;
                let next = &lp[(k + 1) % lp.len()];
                if (c.segment.end() - next.segment.start()).norm() > tol.linear {
                    return invalid(format!(
                        "region {ri} loop {li} is not closed after curve {k}"
                    ));
                }
                if c.segment.is_closed() && lp.len() > 1 {
                    return invalid(format!(
                        "region {ri} loop {li}: a full circle must be a loop on its own"
                    ));
                }
            }
            let mut poly = Vec::new();
            for c in &lp {
                c.segment.polyline(&mut poly);
            }
            let area = crate::profile::area2(&poly) * if flip { -1.0 } else { 1.0 };
            if area.abs() <= tol.linear * tol.linear {
                return invalid(format!("region {ri} loop {li} encloses no area"));
            }
            let want_ccw = li == 0;
            let lp = if (area > 0.0) == want_ccw {
                lp
            } else {
                poly.reverse();
                lp.iter()
                    .rev()
                    .map(|c| ProfileCurve {
                        segment: c.segment.reversed(),
                        source: c.source,
                    })
                    .collect()
            };
            if li > 0 && !point_in_polygon(&all_polys[all_polys.len() - li], &poly[0]) {
                return invalid(format!(
                    "region {ri} hole {} is not inside its outer loop",
                    li - 1
                ));
            }
            all_polys.push(poly);
            loops.push(lp);
        }
        out.push(OrientedRegion { loops });
    }
    if let Some((a, b)) = first_crossing(&all_polys) {
        return invalid(format!(
            "profile loops intersect themselves or each other (loops {a} and {b})"
        ));
    }
    // With no crossings, loops are nested or apart. A region may sit inside another's
    // hole (an island) but not in its material, and holes may not nest.
    let mut first = Vec::with_capacity(out.len());
    let mut k = 0;
    for r in &out {
        first.push(k);
        k += r.loops.len();
    }
    let inside_region = |i: usize, p: &Point2| {
        let polys = &all_polys[first[i]..first[i] + out[i].loops.len()];
        point_in_polygon(&polys[0], p) && !polys[1..].iter().any(|h| point_in_polygon(h, p))
    };
    for j in 0..out.len() {
        let probe = all_polys[first[j]][0];
        if let Some(i) = (0..out.len()).find(|&i| i != j && inside_region(i, &probe)) {
            return invalid(format!("region {j} overlaps region {i}"));
        }
        let holes = first[j] + 1..first[j] + out[j].loops.len();
        for a in holes.clone() {
            if holes
                .clone()
                .any(|b| b != a && point_in_polygon(&all_polys[b], &all_polys[a][0]))
            {
                return invalid(format!("region {j} has a hole inside another hole"));
            }
        }
    }
    Ok(out)
}

fn validate_segment(s: &ProfileSegment, tol: &Tolerance) -> Result<(), String> {
    match *s {
        ProfileSegment::Line { start, end } => {
            if (end - start).norm() <= tol.linear {
                return Err("zero-length line".into());
            }
        }
        ProfileSegment::Arc {
            circle,
            start_angle,
            sweep,
        } => {
            if circle.radius.is_nan() || circle.radius <= tol.linear {
                return Err("arc with non-positive radius".into());
            }
            if !start_angle.is_finite() {
                return Err("arc with a non-finite start angle".into());
            }
            if sweep.is_nan()
                || sweep.abs() * circle.radius <= tol.linear
                || sweep.abs() > TAU + 1e-9
            {
                return Err("arc sweep must be in (0, 2π]".into());
            }
        }
    }
    Ok(())
}

/// Twice the signed area of a polygon.
pub(crate) fn area2(poly: &[Point2]) -> f64 {
    c360_topology::signed_area2(poly)
}

fn point_in_polygon(poly: &[Point2], p: &Point2) -> bool {
    let mut odd = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            odd = !odd;
        }
    }
    odd
}

/// The first pair of loops (indices into `polys`) with properly crossing segments, or the
/// same index twice for a self-intersecting loop.
fn first_crossing(polys: &[Vec<Point2>]) -> Option<(usize, usize)> {
    use c360_core_math::predicates::orient2d;
    let segs: Vec<(usize, usize, Point2, Point2)> = polys
        .iter()
        .enumerate()
        .flat_map(|(li, p)| (0..p.len()).map(move |i| (li, i, p[i], p[(i + 1) % p.len()])))
        .collect();
    for (i, &(la, ia, a0, a1)) in segs.iter().enumerate() {
        for &(lb, ib, b0, b1) in &segs[i + 1..] {
            if la == lb {
                let n = polys[la].len();
                if ib == (ia + 1) % n || ia == (ib + 1) % n {
                    continue; // adjacent segments share a vertex
                }
            }
            let d1 = orient2d(&a0, &a1, &b0);
            let d2 = orient2d(&a0, &a1, &b1);
            let d3 = orient2d(&b0, &b1, &a0);
            let d4 = orient2d(&b0, &b1, &a1);
            if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
                return Some((la, lb));
            }
        }
    }
    None
}
