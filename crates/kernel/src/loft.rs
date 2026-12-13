//! Loft: a solid skinned through two or more planar sections.
//!
//! Each section is one closed loop of lines and arcs. Loops are brought to the same
//! number of curves (a lone circle is split where the other sections have corners,
//! other loops split their longest curves), oriented the same way and rotated so their
//! starts line up. Curve `i` of every section then bounds one lateral face: a B-spline
//! surface interpolating the sections (cubic across sections when there are four or
//! more, exact lines along straight columns), or a plane when the column is flat. The
//! first and last sections become planar caps.

use std::f64::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

use c360_core_math::nalgebra::SVector;
use c360_core_math::{Frame3, Point2, Point3, Tolerance, Vector2, Vector3};
use c360_geometry::{NurbsCurve3, NurbsSurface};
use c360_topology::geom::{EdgeCurve, FaceSurface, PCurve};
use c360_topology::{CoedgeSpec, EdgeId, EntityRef, Solid, VertexId};

use crate::primitives::Built;
use crate::profile::orient_regions;
use crate::{KernelError, Origin, Profile, ProfileCurve, ProfileSegment, ShapeHistory, SourceTag};

fn invalid<T>(m: impl Into<String>) -> Result<T, KernelError> {
    Err(KernelError::InvalidInput(m.into()))
}

/// A section curve in model space, parameterised on `[0, 1]`.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Seg3 {
    Line(Point3, Point3),
    /// `center + r (x cos(θ s) + y sin(θ s))`, `θ > 0`.
    Arc {
        center: Point3,
        x: Vector3,
        y: Vector3,
        radius: f64,
        sweep: f64,
    },
}

impl Seg3 {
    pub(crate) fn at(&self, s: f64) -> Point3 {
        match *self {
            Self::Line(a, b) => a + (b - a) * s,
            Self::Arc {
                center,
                x,
                y,
                radius,
                sweep,
            } => {
                let t = sweep * s;
                center + (x * t.cos() + y * t.sin()) * radius
            }
        }
    }

    fn length(&self) -> f64 {
        match *self {
            Self::Line(a, b) => (b - a).norm(),
            Self::Arc { radius, sweep, .. } => radius * sweep,
        }
    }

    fn reversed(&self) -> Self {
        match *self {
            Self::Line(a, b) => Self::Line(b, a),
            Self::Arc {
                center,
                x,
                y,
                radius,
                sweep,
            } => {
                // Start at the old end, turning the other way.
                let (s, c) = sweep.sin_cos();
                let end = x * c + y * s;
                let tangent = -x * s + y * c;
                Self::Arc {
                    center,
                    x: end,
                    y: -tangent,
                    radius,
                    sweep,
                }
            }
        }
    }

    /// The two halves.
    fn halves(&self) -> (Self, Self) {
        self.split_at(0.5)
    }

    fn split_at(&self, s: f64) -> (Self, Self) {
        match *self {
            Self::Line(a, b) => {
                let m = self.at(s);
                (Self::Line(a, m), Self::Line(m, b))
            }
            Self::Arc {
                center,
                x,
                y,
                radius,
                sweep,
            } => {
                let t = sweep * s;
                let (sn, cs) = t.sin_cos();
                let x2 = x * cs + y * sn;
                let y2 = -x * sn + y * cs;
                (
                    Self::Arc {
                        center,
                        x,
                        y,
                        radius,
                        sweep: t,
                    },
                    Self::Arc {
                        center,
                        x: x2,
                        y: y2,
                        radius,
                        sweep: sweep - t,
                    },
                )
            }
        }
    }

    fn is_line(&self) -> bool {
        matches!(self, Self::Line(..))
    }

    fn is_full_circle(&self) -> bool {
        matches!(self, Self::Arc { sweep, .. } if *sweep >= TAU - 1e-9)
    }
}

/// A section loop: curves with their source tags, the section plane and its centroid.
#[derive(Debug, Clone)]
pub(crate) struct Section {
    pub(crate) curves: Vec<(Seg3, SourceTag)>,
    pub(crate) plane: Frame3,
    pub(crate) centroid: Point3,
}

impl Section {
    /// The outer loop of a one-region profile, counter-clockwise about its plane normal.
    pub(crate) fn from_profile(profile: &Profile, tol: &Tolerance) -> Result<Self, KernelError> {
        if profile.regions.len() != 1 {
            return invalid("each loft section must be exactly one closed region");
        }
        if !profile.regions[0].holes.is_empty() {
            return Err(KernelError::Unsupported(
                "lofting or sweeping profiles with holes",
            ));
        }
        let regions = orient_regions(profile, false, tol)?;
        let curves: Vec<(Seg3, SourceTag)> = regions[0].loops[0]
            .iter()
            .map(|c| (seg3(profile, c), c.source))
            .collect();
        Ok(Self::new(curves, profile.plane))
    }

    pub(crate) fn new(curves: Vec<(Seg3, SourceTag)>, plane: Frame3) -> Self {
        let mut sum = Vector3::zeros();
        let mut n = 0.0;
        for (c, _) in &curves {
            for k in 0..8 {
                sum += c.at(k as f64 / 8.0).coords;
                n += 1.0;
            }
        }
        Self {
            centroid: Point3::from(sum / n),
            curves,
            plane,
        }
    }

    fn vertices(&self) -> Vec<Point3> {
        self.curves.iter().map(|(c, _)| c.at(0.0)).collect()
    }

    pub(crate) fn reverse(&mut self) {
        self.curves = self
            .curves
            .iter()
            .rev()
            .map(|(c, s)| (c.reversed(), *s))
            .collect();
        self.plane = Frame3::new(
            self.plane.origin,
            -self.plane.z.into_inner(),
            self.plane.x.into_inner(),
        )
        .expect("flipped frame");
    }
}

fn seg3(profile: &Profile, c: &ProfileCurve) -> Seg3 {
    match c.segment {
        ProfileSegment::Line { start, end } => {
            Seg3::Line(profile.to_world(&start), profile.to_world(&end))
        }
        ProfileSegment::Arc {
            circle,
            start_angle,
            sweep,
        } => {
            let a = start_angle + circle.x_axis.y.atan2(circle.x_axis.x);
            let dir = |v: Vector2| profile.plane.vector_to_world(&Vector3::new(v.x, v.y, 0.0));
            let x = dir(Vector2::new(a.cos(), a.sin()));
            let y = dir(Vector2::new(-a.sin(), a.cos()) * sweep.signum());
            Seg3::Arc {
                center: profile.to_world(&circle.center),
                x,
                y,
                radius: circle.radius,
                sweep: sweep.abs(),
            }
        }
    }
}

/// Bring every section to `n` curves.
fn equalize(sections: &mut [Section]) {
    let n = sections.iter().map(|s| s.curves.len()).max().unwrap_or(0);
    let reference = sections
        .iter()
        .find(|s| s.curves.len() == n)
        .map(|s| (s.vertices(), s.centroid))
        .expect("some section has n curves");
    for s in sections.iter_mut() {
        if s.curves.len() == n {
            continue;
        }
        if s.curves.len() == 1 && s.curves[0].0.is_full_circle() {
            // Split a circle where the reference has corners, so they meet like a
            // square lofted to a circle should.
            let (Seg3::Arc { x, y, .. }, tag) = s.curves[0] else {
                unreachable!("checked")
            };
            let mut angles: Vec<f64> = reference
                .0
                .iter()
                .map(|v| {
                    let d = v - reference.1;
                    d.dot(&y).atan2(d.dot(&x)).rem_euclid(TAU)
                })
                .collect();
            angles.sort_by(f64::total_cmp);
            angles.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            if angles.len() == n {
                let circle = s.curves[0].0;
                let mut curves = Vec::with_capacity(n);
                for k in 0..n {
                    let a0 = angles[k];
                    let a1 = if k + 1 < n {
                        angles[k + 1]
                    } else {
                        angles[0] + TAU
                    };
                    let (rest, _) = circle.split_at(a1 / TAU);
                    let (_, piece) = rest.split_at(a0 / a1);
                    curves.push((piece, tag));
                }
                s.curves = curves;
                continue;
            }
        }
        while s.curves.len() < n {
            let (i, _) = s
                .curves
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.0.length().total_cmp(&b.1.0.length()))
                .expect("non-empty loop");
            let (c, tag) = s.curves[i];
            let (a, b) = c.halves();
            s.curves[i] = (a, tag);
            s.curves.insert(i + 1, (b, tag));
        }
    }
}

/// Rotate each section's loop so its start lines up with the previous section's.
fn align(sections: &mut [Section]) {
    for k in 1..sections.len() {
        let (prev, rest) = sections.split_at_mut(k);
        let (p, s) = (&prev[k - 1], &mut rest[0]);
        let n = s.curves.len();
        if n == 1 {
            // A lone circle: restart it at the angle nearest the previous start.
            if let (
                Seg3::Arc {
                    center,
                    x,
                    y,
                    radius,
                    sweep,
                },
                tag,
            ) = s.curves[0]
            {
                let d = p.curves[0].0.at(0.0) - p.centroid;
                let a = d.dot(&y).atan2(d.dot(&x)).rem_euclid(TAU);
                let (sn, cs) = a.sin_cos();
                s.curves[0] = (
                    Seg3::Arc {
                        center,
                        x: x * cs + y * sn,
                        y: -x * sn + y * cs,
                        radius,
                        sweep,
                    },
                    tag,
                );
            }
            continue;
        }
        let pv: Vec<Vector3> = p.vertices().iter().map(|v| v - p.centroid).collect();
        let sv: Vec<Vector3> = s.vertices().iter().map(|v| v - s.centroid).collect();
        let cost = |r: usize| -> f64 {
            (0..n)
                .map(|i| (sv[(i + r) % n] - pv[i]).norm_squared())
                .sum()
        };
        let best = (0..n)
            .min_by(|a, b| cost(*a).total_cmp(&cost(*b)))
            .unwrap_or(0);
        s.curves.rotate_left(best);
    }
}

/// Parameters `0 = v₀ < … < v_K = 1` of the sections, by distance between centroids.
fn section_params(sections: &[Section]) -> Result<Vec<f64>, KernelError> {
    let mut v = vec![0.0];
    for w in sections.windows(2) {
        let d = (w[1].centroid - w[0].centroid).norm();
        if d <= 1e-9 {
            return invalid("two loft sections are in the same place");
        }
        v.push(v.last().copied().unwrap_or(0.0) + d);
    }
    let total = *v.last().expect("non-empty");
    Ok(v.into_iter().map(|x| x / total).collect())
}

/// The surface of one column, and whether its `u` direction is straight in every
/// section.
fn column_surface(curves: &[Seg3], v: &[f64]) -> Result<(NurbsSurface, bool), KernelError> {
    let straight = curves.iter().all(Seg3::is_line);
    let (q, degree) = if straight {
        (2, 1)
    } else {
        let max_sweep = curves
            .iter()
            .map(|c| match c {
                Seg3::Arc { sweep, .. } => *sweep,
                Seg3::Line(..) => 0.0,
            })
            .fold(0.0, f64::max);
        let quarters = (max_sweep / FRAC_PI_2).ceil().max(1.0) as usize;
        (8 * quarters + 1, 3)
    };
    let params: Vec<f64> = (0..q).map(|j| j as f64 / (q - 1) as f64).collect();
    let fail = |e: c360_geometry::GeometryError| KernelError::Failed {
        op: "loft",
        stage: "skin",
        reason: e.to_string(),
        at: None,
    };
    let section_curves: Vec<NurbsCurve3> = curves
        .iter()
        .map(|c| {
            let pts: Vec<SVector<f64, 3>> = params.iter().map(|&s| c.at(s).coords).collect();
            NurbsCurve3::interpolate(&pts, degree, Some(&params)).map_err(fail)
        })
        .collect::<Result<_, _>>()?;
    let knots_u = section_curves[0].knots().clone();
    let ncu = section_curves[0].control_points().len();
    let degree_v = 3.min(v.len() - 1);
    let mut net = Vec::new();
    let mut knots_v = None;
    for j in 0..ncu {
        let pts: Vec<SVector<f64, 3>> = section_curves
            .iter()
            .map(|c| c.control_points()[j])
            .collect();
        let across = NurbsCurve3::interpolate(&pts, degree_v, Some(v)).map_err(fail)?;
        knots_v.get_or_insert_with(|| across.knots().clone());
        net.push(across);
    }
    let knots_v = knots_v.expect("at least one control point");
    let ncv = net[0].control_points().len();
    let mut points = Vec::with_capacity(ncu * ncv);
    for c in &net {
        points.extend(c.control_points().iter().map(|p| Point3::from(*p)));
    }
    let surface = NurbsSurface::bspline(knots_u, knots_v, points).map_err(fail)?;
    Ok((surface, straight))
}

/// The plane through a control net, if it is flat within `tol`, with `z` along the
/// surface's natural normal.
fn flat_plane(s: &NurbsSurface, tol: f64) -> Option<Frame3> {
    let pts = s.control_points();
    let e = c360_geometry::Surface::eval(s, 0.5, 0.5);
    let n = e.du.cross(&e.dv);
    let o = pts[0];
    let n = if n.norm() > 1e-12 {
        n.normalize()
    } else {
        let (nu, nv) = s.counts();
        let a = pts[(nu - 1) * nv] - o;
        let b = pts[nv - 1] - o;
        b.cross(&a).try_normalize(1e-12)?
    };
    let centroid = Point3::from(pts.iter().map(|p| p.coords).sum::<Vector3>() / pts.len() as f64);
    if pts.iter().all(|p| (p - centroid).dot(&n).abs() <= tol) {
        let x = (pts[pts.len() - 1] - o)
            .try_normalize(1e-12)
            .unwrap_or_else(Vector3::x);
        Frame3::new(centroid, n, x).or_else(|| Frame3::from_normal(centroid, n))
    } else {
        None
    }
}

/// Build a lofted solid through `sections` (at least two).
pub(crate) fn loft(profiles: &[Profile], tol: &Tolerance) -> Result<Built, KernelError> {
    if profiles.len() < 2 {
        return invalid("a loft needs at least two sections");
    }
    let sections: Vec<Section> = profiles
        .iter()
        .map(|p| Section::from_profile(p, tol))
        .collect::<Result<_, _>>()?;
    let first = sections[0].centroid;
    let last = sections[sections.len() - 1].centroid;
    let along = last - first;
    if along.norm() <= tol.linear {
        return invalid("the first and last sections are in the same place");
    }
    let mut sections = sections;
    for s in &mut sections {
        if s.plane.z.dot(&along) < 0.0 {
            s.reverse();
        }
    }
    skin(sections, tol)
}

/// Skin sections into a closed solid. Every section's plane normal must point the way
/// the sections advance (its loop runs counter-clockwise about it).
pub(crate) fn skin(mut sections: Vec<Section>, tol: &Tolerance) -> Result<Built, KernelError> {
    if sections.iter().all(|s| s.curves.len() == 1) {
        // Only circles: line their starts up, then cut each into quarters, so no lateral
        // face wraps all the way round onto itself (a seam the boolean cannot tell apart).
        align(&mut sections);
        for s in &mut sections {
            let (c, tag) = s.curves[0];
            let (a, b) = c.halves();
            let (a1, a2) = a.halves();
            let (b1, b2) = b.halves();
            s.curves = vec![(a1, tag), (a2, tag), (b1, tag), (b2, tag)];
        }
    }
    equalize(&mut sections);
    align(&mut sections);
    let v = section_params(&sections)?;
    let n = sections[0].curves.len();
    let k_last = sections.len() - 1;

    let mut solid = Solid::new();
    let lump = solid.add_lump();
    let shell = solid.add_shell(lump);
    let mut history = ShapeHistory::default();

    let mut columns = Vec::with_capacity(n);
    for i in 0..n {
        let curves: Vec<Seg3> = sections.iter().map(|s| s.curves[i].0).collect();
        columns.push(column_surface(&curves, &v)?);
    }
    let start: Vec<VertexId> = sections[0]
        .vertices()
        .iter()
        .map(|p| solid.add_vertex(*p))
        .collect();
    let end: Vec<VertexId> = sections[k_last]
        .vertices()
        .iter()
        .map(|p| solid.add_vertex(*p))
        .collect();
    // Rails: the u = 0 iso-curve of each column, from the first section to the last.
    let mut rails: Vec<EdgeId> = Vec::with_capacity(n);
    for (i, (surface, _)) in columns.iter().enumerate() {
        let e = if v.len() == 2 {
            solid.add_line_edge(start[i], end[i])?
        } else {
            let c = surface.iso_u(0.0);
            solid.add_edge(EdgeCurve::Nurbs(Arc::new(c)), 0.0, 1.0, start[i], end[i])?
        };
        history.generated.push((
            Origin::ProfileVertex {
                source: sections[0].curves[i].1,
            },
            EntityRef::Edge(e),
        ));
        rails.push(e);
    }
    let mut bottoms = Vec::with_capacity(n);
    let mut tops = Vec::with_capacity(n);
    for (i, (surface, straight)) in columns.iter().enumerate() {
        let j = (i + 1) % n;
        let source = sections[0].curves[i].1;
        let cap_edge = |solid: &mut Solid, at: f64, a: VertexId, b: VertexId| {
            if *straight {
                solid.add_line_edge(a, b)
            } else {
                solid.add_edge(
                    EdgeCurve::Nurbs(Arc::new(surface.iso_v(at))),
                    0.0,
                    1.0,
                    a,
                    b,
                )
            }
        };
        let eb = cap_edge(&mut solid, 0.0, start[i], start[j])?;
        let et = cap_edge(&mut solid, 1.0, end[i], end[j])?;
        let (face_surface, pcurves) = match flat_plane(surface, tol.linear * 0.1) {
            Some(frame) => (FaceSurface::plane(frame), false),
            None => (FaceSurface::nurbs(surface.clone()), true),
        };
        let pc = |u0: f64, v0: f64, du: f64, dv: f64| {
            pcurves.then(|| PCurve::new(Point2::new(u0, v0), Vector2::new(du, dv)))
        };
        let spec = |e, fwd, p: Option<PCurve>| CoedgeSpec {
            edge: e,
            forward: fwd,
            pcurve: p,
        };
        let lp = vec![
            spec(eb, true, pc(0.0, 0.0, 1.0, 0.0)),
            spec(rails[j], true, pc(1.0, 0.0, 0.0, 1.0)),
            spec(et, false, pc(0.0, 1.0, 1.0, 0.0)),
            spec(rails[i], false, pc(0.0, 0.0, 0.0, 1.0)),
        ];
        let f = solid.add_face(shell, face_surface, true, &[lp])?;
        history
            .generated
            .push((Origin::Profile { source }, EntityRef::Face(f)));
        for (e, start) in [(eb, true), (et, false)] {
            history
                .generated
                .push((Origin::ProfileCapEdge { source, start }, EntityRef::Edge(e)));
        }
        bottoms.push(eb);
        tops.push(et);
    }
    // Caps.
    for (start, section, edges) in [
        (true, &sections[0], &bottoms),
        (false, &sections[k_last], &tops),
    ] {
        let z = if start {
            -section.plane.z.into_inner()
        } else {
            section.plane.z.into_inner()
        };
        let frame = Frame3::new(section.centroid, z, section.plane.x.into_inner())
            .expect("cap frame from a section frame");
        let lp: Vec<CoedgeSpec> = if start {
            edges
                .iter()
                .rev()
                .map(|&e| CoedgeSpec::new(e, false))
                .collect()
        } else {
            edges.iter().map(|&e| CoedgeSpec::new(e, true)).collect()
        };
        let f = solid.add_face(shell, FaceSurface::plane(frame), true, &[lp])?;
        history
            .generated
            .push((Origin::Cap { start }, EntityRef::Face(f)));
    }
    Ok(Built { solid, history })
}
