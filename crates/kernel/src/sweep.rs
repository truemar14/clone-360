//! Extrude and revolve: sweeping planar profiles into solids.
//!
//! Both build the B-rep directly: a vertex per profile vertex per station, an edge per
//! profile curve per station, a lateral edge (extrude) or parallel circle (revolve) per
//! profile vertex, and a face per profile curve, each with exact analytic geometry and
//! p-curves. Every entity is recorded in the shape history against the profile curve it
//! came from.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use c360_core_math::{
    Frame3, Point2, Point3, Tolerance, UnitVector2, UnitVector3, Vector2, Vector3,
};
use c360_geometry::{Circle2, Circle3};
use c360_topology::geom::{Cone, Cylinder, EdgeCurve, FaceSurface, PCurve, Sphere, Torus};
use c360_topology::{CoedgeSpec, EdgeId, EntityRef, ShellId, Solid, VertexId};

use crate::primitives::Built;
use crate::profile::{OrientedRegion, orient_regions};
use crate::{
    Axis, Extent, KernelError, Origin, Profile, ProfileCurve, ProfileSegment, Region, ShapeHistory,
};

fn pc(u0: f64, v0: f64, du: f64, dv: f64) -> PCurve {
    PCurve::new(Point2::new(u0, v0), Vector2::new(du, dv))
}

fn unit(v: Vector3) -> UnitVector3 {
    UnitVector3::new_normalize(v)
}

/// Record helper.
struct History(ShapeHistory);

impl History {
    fn add(&mut self, origin: Origin, entity: EntityRef) {
        self.0.generated.push((origin, entity));
    }
}

// ------------------------------------------------------------------------------------
// Extrude
// ------------------------------------------------------------------------------------

pub(crate) fn extrude(
    profile: &Profile,
    extent: &Extent,
    tol: &Tolerance,
) -> Result<Built, KernelError> {
    let (dir, a, b) = match *extent {
        Extent::Distance { dir, distance } => (dir, distance.min(0.0), distance.max(0.0)),
        Extent::Symmetric { dir, distance } => (dir, -distance.abs() / 2.0, distance.abs() / 2.0),
        Extent::TwoSided {
            dir,
            forward,
            backward,
        } => (dir, -backward, forward),
        Extent::UpToFace {
            dir,
            ref body,
            face,
        } => return crate::up_to::extrude_up_to_face(profile, dir, body, face, tol),
    };
    if !(a.is_finite() && b.is_finite()) || b - a <= tol.linear {
        return Err(KernelError::InvalidInput(
            "extrude distance must be non-zero".into(),
        ));
    }
    let d = dir.into_inner();
    let n = profile.plane.z.into_inner();
    let dn = d.dot(&n);
    if dn.abs() < 1e-9 {
        return Err(KernelError::InvalidInput(
            "extrude direction lies in the profile plane".into(),
        ));
    }
    let normal_extrude = dn.abs() >= 1.0 - 1e-12;
    let regions = orient_regions(profile, dn < 0.0, tol)?;

    let mut solid = Solid::new();
    let mut history = History(ShapeHistory::default());
    for region in &regions {
        if !normal_extrude
            && region
                .loops
                .iter()
                .flatten()
                .any(|c| matches!(c.segment, ProfileSegment::Arc { .. }))
        {
            return Err(KernelError::Unsupported(
                "extruding arcs in a direction other than the profile normal",
            ));
        }
        extrude_region(&mut solid, &mut history, profile, region, d, (a, b), dn)?;
    }
    Ok(Built {
        solid,
        history: history.0,
    })
}

struct ExtrudedLoop {
    bottom: Vec<EdgeId>,
    top: Vec<EdgeId>,
}

fn extrude_region(
    solid: &mut Solid,
    history: &mut History,
    profile: &Profile,
    region: &OrientedRegion,
    d: Vector3,
    (a, b): (f64, f64),
    dn: f64,
) -> Result<(), KernelError> {
    let lump = solid.add_lump();
    let shell = solid.add_shell(lump);
    let h = b - a;
    let at = |p: &Point2, s: f64| profile.to_world(p) + d * s;
    let mut loops = Vec::new();
    for lp in &region.loops {
        let m = lp.len();
        let starts: Vec<Point2> = lp.iter().map(|c| c.segment.start()).collect();
        let vb: Vec<VertexId> = starts.iter().map(|p| solid.add_vertex(at(p, a))).collect();
        let vt: Vec<VertexId> = starts.iter().map(|p| solid.add_vertex(at(p, b))).collect();
        let lateral: Vec<EdgeId> = (0..m)
            .map(|i| solid.add_line_edge(vb[i], vt[i]))
            .collect::<Result<_, _>>()?;
        let mut bottom = Vec::with_capacity(m);
        let mut top = Vec::with_capacity(m);
        for (i, c) in lp.iter().enumerate() {
            let j = (i + 1) % m;
            history.add(
                Origin::ProfileVertex { source: c.source },
                EntityRef::Edge(lateral[i]),
            );
            let (eb, et, side) = match c.segment {
                ProfileSegment::Line { .. } => {
                    let eb = solid.add_line_edge(vb[i], vb[j])?;
                    let et = solid.add_line_edge(vt[i], vt[j])?;
                    let p0 = solid.vertex(vb[i]).point;
                    let x = solid.vertex(vb[j]).point - p0;
                    // Profile loops run counter-clockwise about d, so the outward side
                    // is to the right: tangent × d.
                    let frame = Frame3::new(p0, x.cross(&d), x).ok_or_else(|| {
                        KernelError::InvalidInput("degenerate extrude side face".into())
                    })?;
                    let loop_ = vec![
                        CoedgeSpec::new(eb, true),
                        CoedgeSpec::new(lateral[j], true),
                        CoedgeSpec::new(et, false),
                        CoedgeSpec::new(lateral[i], false),
                    ];
                    let f = solid.add_face(shell, FaceSurface::plane(frame), true, &[loop_])?;
                    (eb, et, f)
                }
                ProfileSegment::Arc {
                    circle,
                    start_angle,
                    sweep,
                } => {
                    let c3 = at(&circle.center, a);
                    let start = solid.vertex(vb[i]).point;
                    // Turning counter-clockwise about the plane normal means about d when
                    // d points to the same side.
                    let ccw = (sweep > 0.0) == (dn > 0.0);
                    let axis = if ccw { d } else { -d };
                    let frame = Frame3::new(c3, axis, start - c3).ok_or_else(|| {
                        KernelError::InvalidInput("degenerate arc in profile".into())
                    })?;
                    let span = sweep.abs();
                    let r = circle.radius;
                    let bottom_circle = EdgeCurve::Circle(Circle3 { frame, radius: r });
                    let top_circle = EdgeCurve::Circle(Circle3 {
                        frame: Frame3 {
                            origin: c3 + d * h,
                            ..frame
                        },
                        radius: r,
                    });
                    let eb = solid.add_edge(bottom_circle, 0.0, span, vb[i], vb[j])?;
                    let et = solid.add_edge(top_circle, 0.0, span, vt[i], vt[j])?;
                    let vh = h * d.dot(&axis);
                    let surface = FaceSurface::Cylinder(Cylinder { frame, radius: r });
                    let mid = start_angle + sweep / 2.0;
                    let tangent2 = Vector2::new(-mid.sin(), mid.cos()) * sweep.signum();
                    let tangent = profile
                        .plane
                        .vector_to_world(&Vector3::new(tangent2.x, tangent2.y, 0.0));
                    let mid_point =
                        at(&(circle.center + Vector2::new(mid.cos(), mid.sin()) * r), a);
                    let same_sense = surface.normal_near(&mid_point).dot(&tangent.cross(&d)) > 0.0;
                    let loop_ = vec![
                        CoedgeSpec::with_pcurve(eb, true, pc(0.0, 0.0, 1.0, 0.0)),
                        CoedgeSpec::with_pcurve(lateral[j], true, pc(span, 0.0, 0.0, vh)),
                        CoedgeSpec::with_pcurve(et, false, pc(0.0, vh, 1.0, 0.0)),
                        CoedgeSpec::with_pcurve(lateral[i], false, pc(0.0, 0.0, 0.0, vh)),
                    ];
                    let f = solid.add_face(shell, surface, same_sense, &[loop_])?;
                    (eb, et, f)
                }
            };
            history.add(Origin::Profile { source: c.source }, EntityRef::Face(side));
            history.add(
                Origin::ProfileCapEdge {
                    source: c.source,
                    start: true,
                },
                EntityRef::Edge(eb),
            );
            history.add(
                Origin::ProfileCapEdge {
                    source: c.source,
                    start: false,
                },
                EntityRef::Edge(et),
            );
            bottom.push(eb);
            top.push(et);
        }
        loops.push(ExtrudedLoop { bottom, top });
    }

    // Caps: the bottom faces against the sweep, the top along it.
    let n = profile.plane.z.into_inner() * dn.signum();
    let x = profile.plane.x.into_inner();
    for (start, offset) in [(true, a), (false, b)] {
        let origin = profile.plane.origin + d * offset;
        let z = if start { -n } else { n };
        let frame = Frame3::new(origin, z, x).expect("cap frame from orthonormal axes");
        let specs: Vec<Vec<CoedgeSpec>> = loops
            .iter()
            .map(|l| {
                if start {
                    l.bottom
                        .iter()
                        .rev()
                        .map(|&e| CoedgeSpec::new(e, false))
                        .collect()
                } else {
                    l.top.iter().map(|&e| CoedgeSpec::new(e, true)).collect()
                }
            })
            .collect();
        let f = solid.add_face(shell, FaceSurface::plane(frame), true, &specs)?;
        history.add(Origin::Cap { start }, EntityRef::Face(f));
    }
    Ok(())
}

// ------------------------------------------------------------------------------------
// Revolve
// ------------------------------------------------------------------------------------

/// Revolution frame: origin on the axis, `z` along it, `x` towards the profile.
struct RevFrame {
    frame: Frame3,
}

impl RevFrame {
    fn radial(&self, u: f64) -> Vector3 {
        self.frame.x.into_inner() * u.cos() + self.frame.y.into_inner() * u.sin()
    }

    /// The point at radius `r`, height `h`, rotated by `u`.
    fn at(&self, u: f64, rh: Point2) -> Point3 {
        self.frame.origin + self.radial(u) * rh.x + self.frame.z.into_inner() * rh.y
    }

    /// A frame on the axis at height `h` with the revolution's axes.
    fn at_height(&self, h: f64) -> Frame3 {
        Frame3 {
            origin: self.frame.origin + self.frame.z.into_inner() * h,
            ..self.frame
        }
    }
}

pub(crate) fn revolve(
    profile: &Profile,
    axis: &Axis,
    angle: f64,
    tol: &Tolerance,
) -> Result<Built, KernelError> {
    let invalid = |m: &str| Err(KernelError::InvalidInput(m.into()));
    if !angle.is_finite() || angle.abs() <= 1e-9 {
        return invalid("revolve angle must be non-zero");
    }
    if angle.abs() > TAU + 1e-9 {
        return invalid("revolve angle must be at most one full turn");
    }
    let full = angle.abs() >= TAU - 1e-9;
    let theta = if full { TAU } else { angle.abs() };
    let z = axis.direction.into_inner() * angle.signum();
    let n = profile.plane.z.into_inner();
    if z.dot(&n).abs() > 1e-7 || (axis.origin - profile.plane.origin).dot(&n).abs() > tol.linear {
        return invalid("revolve axis must lie in the profile plane");
    }

    // Pick x (towards the profile) and check the profile stays on one side of the axis.
    let x0 = n.cross(&z).normalize();
    let mut samples = Vec::new();
    for c in profile
        .regions
        .iter()
        .flat_map(|r| r.outer.iter().chain(r.holes.iter().flatten()))
    {
        let mut poly = Vec::new();
        c.segment.polyline(&mut poly);
        poly.push(c.segment.end());
        if let ProfileSegment::Arc { .. } = c.segment {
            // Dense sampling so an arc bulging across the axis is caught.
            poly.extend((0..=64).map(|k| c.segment.point_at(k as f64 / 64.0)));
        }
        samples.extend(
            poly.iter()
                .map(|p| (profile.to_world(p) - axis.origin).dot(&x0)),
        );
    }
    let (lo, hi) = samples
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &r| {
            (l.min(r), h.max(r))
        });
    if lo < -tol.linear && hi > tol.linear {
        return invalid("revolve profile crosses the axis");
    }
    let x = if hi > tol.linear { x0 } else { -x0 };
    let rev = RevFrame {
        frame: Frame3::new(axis.origin, z, x).expect("axis and x are perpendicular"),
    };

    // Re-express the profile in (r, h) coordinates of the revolution frame. Profile
    // points snap onto the axis within tolerance; arc centres may lie on either side.
    let to_rh_exact = |p: &Point2| {
        let d = profile.to_world(p) - axis.origin;
        Point2::new(d.dot(&x), d.dot(&z))
    };
    let to_rh = |p: &Point2| {
        let q = to_rh_exact(p);
        Point2::new(
            if q.x.abs() <= tol.linear {
                0.0
            } else {
                q.x.max(0.0)
            },
            q.y,
        )
    };
    let px = profile.plane.x.into_inner();
    let py = profile.plane.y.into_inner();
    let det = px.dot(&x) * py.dot(&z) - py.dot(&x) * px.dot(&z);
    let map_curve = |c: &ProfileCurve| -> ProfileCurve {
        let segment = match c.segment {
            ProfileSegment::Line { start, end } => ProfileSegment::Line {
                start: to_rh(&start),
                end: to_rh(&end),
            },
            ProfileSegment::Arc { circle, sweep, .. } => {
                let center = to_rh_exact(&circle.center);
                let s = to_rh_exact(&c.segment.start());
                ProfileSegment::Arc {
                    circle: Circle2 {
                        center,
                        radius: circle.radius,
                        x_axis: UnitVector2::new_unchecked(Vector2::x()),
                    },
                    start_angle: (s.y - center.y).atan2(s.x - center.x),
                    sweep: sweep * det.signum(),
                }
            }
        };
        ProfileCurve {
            segment,
            source: c.source,
        }
    };
    let rh_profile = Profile {
        plane: Frame3 {
            origin: axis.origin,
            x: rev.frame.x,
            y: rev.frame.z,
            z: -rev.frame.y,
        },
        regions: profile
            .regions
            .iter()
            .map(|r| Region {
                outer: r.outer.iter().map(map_curve).collect(),
                holes: r
                    .holes
                    .iter()
                    .map(|h| h.iter().map(map_curve).collect())
                    .collect(),
            })
            .collect(),
    };
    let regions = orient_regions(&rh_profile, false, tol)?;

    let mut solid = Solid::new();
    let mut history = History(ShapeHistory::default());
    for region in &regions {
        RevolveBuilder {
            solid: &mut solid,
            history: &mut history,
            rev: &rev,
            theta,
            full,
            tol: *tol,
            vertices: HashMap::new(),
        }
        .region(region)?;
    }
    Ok(Built {
        solid,
        history: history.0,
    })
}

/// What a profile curve sweeps into.
#[derive(Debug, Clone, Copy)]
enum SweptKind {
    /// A line on the axis: no face.
    OnAxis,
    /// A line perpendicular to the axis: a planar disc or annulus sector.
    Planar,
    /// Anything else: a curved face with p-curves.
    Curved,
}

struct RevolveBuilder<'a> {
    solid: &'a mut Solid,
    history: &'a mut History,
    rev: &'a RevFrame,
    theta: f64,
    full: bool,
    tol: Tolerance,
    /// (loop, profile vertex, station) → vertex; on-axis vertices use station 0.
    vertices: HashMap<(usize, usize, usize), VertexId>,
}

impl RevolveBuilder<'_> {
    fn on_axis(&self, p: &Point2) -> bool {
        p.x <= self.tol.linear
    }

    fn station_angle(&self, s: usize) -> f64 {
        if s == 0 { 0.0 } else { self.theta }
    }

    fn vertex(&mut self, l: usize, i: usize, s: usize, rh: Point2) -> VertexId {
        let s = if self.full || self.on_axis(&rh) { 0 } else { s };
        let p = self.rev.at(self.station_angle(s), rh);
        *self
            .vertices
            .entry((l, i, s))
            .or_insert_with(|| self.solid.add_vertex(p))
    }

    fn kind(&self, c: &ProfileCurve) -> SweptKind {
        match c.segment {
            ProfileSegment::Line { start, end } => {
                if self.on_axis(&start) && self.on_axis(&end) {
                    SweptKind::OnAxis
                } else if (end.y - start.y).abs() <= self.tol.linear {
                    SweptKind::Planar
                } else {
                    SweptKind::Curved
                }
            }
            ProfileSegment::Arc { .. } => SweptKind::Curved,
        }
    }

    /// The profile curve rotated to station `s`, as an edge curve with its parameter range.
    fn profile_edge_curve(&self, c: &ProfileCurve, s: usize) -> (EdgeCurve, f64, f64) {
        let u = self.station_angle(s);
        match c.segment {
            ProfileSegment::Line { start, end } => (
                EdgeCurve::line_between(self.rev.at(u, start), self.rev.at(u, end)),
                0.0,
                1.0,
            ),
            ProfileSegment::Arc {
                circle,
                start_angle,
                sweep,
            } => {
                let radial = unit(self.rev.radial(u));
                let up = if sweep > 0.0 {
                    self.rev.frame.z
                } else {
                    -self.rev.frame.z
                };
                let frame = Frame3 {
                    origin: self.rev.at(u, circle.center),
                    x: radial,
                    y: up,
                    z: unit(radial.cross(&up)),
                };
                let phi0 = normalize_angle(start_angle);
                let t0 = if sweep > 0.0 { phi0 } else { -phi0 };
                (
                    EdgeCurve::Circle(Circle3 {
                        frame,
                        radius: circle.radius,
                    }),
                    t0,
                    t0 + sweep.abs(),
                )
            }
        }
    }

    fn region(&mut self, region: &OrientedRegion) -> Result<(), KernelError> {
        let lump = self.solid.add_lump();
        let mut shell = self.solid.add_shell(lump);
        let stations = if self.full { 1 } else { 2 };
        // Profile edges per loop per station (None where the curve sweeps no edge).
        let mut cap_edges: Vec<[Vec<Option<EdgeId>>; 2]> = Vec::new();
        for (l, lp) in region.loops.iter().enumerate() {
            if self.full && l > 0 {
                // Each loop of a full revolution bounds its own closed shell; holes become
                // voids.
                shell = self.solid.add_shell(lump);
            }
            let m = lp.len();
            let rh: Vec<Point2> = lp.iter().map(|c| c.segment.start()).collect();

            // Parallel circles swept by profile vertices off the axis.
            let mut circles: Vec<Option<EdgeId>> = Vec::with_capacity(m);
            for i in 0..m {
                if self.on_axis(&rh[i]) {
                    circles.push(None);
                    continue;
                }
                let v0 = self.vertex(l, i, 0, rh[i]);
                let v1 = self.vertex(l, i, 1, rh[i]);
                let curve = EdgeCurve::Circle(Circle3 {
                    frame: self.rev.at_height(rh[i].y),
                    radius: rh[i].x,
                });
                let e = self.solid.add_edge(curve, 0.0, self.theta, v0, v1)?;
                self.history.add(
                    Origin::ProfileVertex {
                        source: lp[i].source,
                    },
                    EntityRef::Edge(e),
                );
                circles.push(Some(e));
            }

            // Profile edges at each station.
            let mut edges: [Vec<Option<EdgeId>>; 2] = [vec![None; m], vec![None; m]];
            for (i, c) in lp.iter().enumerate() {
                let j = (i + 1) % m;
                let kind = self.kind(c);
                let needed = match kind {
                    SweptKind::OnAxis | SweptKind::Planar => !self.full,
                    SweptKind::Curved => true,
                };
                if !needed {
                    continue;
                }
                for s in 0..stations {
                    if s == 1 && matches!(kind, SweptKind::OnAxis) {
                        edges[1][i] = edges[0][i];
                        continue;
                    }
                    let (curve, t0, t1) = self.profile_edge_curve(c, s);
                    let a = self.vertex(l, i, s, rh[i]);
                    let b = self.vertex(l, j, s, rh[j]);
                    let e = self.solid.add_edge(curve, t0, t1, a, b)?;
                    self.history.add(
                        Origin::ProfileCapEdge {
                            source: c.source,
                            start: s == 0,
                        },
                        EntityRef::Edge(e),
                    );
                    edges[s][i] = Some(e);
                }
                if self.full {
                    edges[1][i] = edges[0][i];
                }
            }

            // Swept faces.
            for (i, c) in lp.iter().enumerate() {
                let j = (i + 1) % m;
                let kind = self.kind(c);
                if matches!(kind, SweptKind::OnAxis) {
                    continue;
                }
                let face = self.swept_face(
                    shell,
                    c,
                    kind,
                    (circles[i], circles[j]),
                    (edges[0][i], edges[1][i]),
                )?;
                self.history
                    .add(Origin::Profile { source: c.source }, EntityRef::Face(face));
            }
            cap_edges.push(edges);
        }

        if !self.full {
            let f = &self.rev.frame;
            let caps = [
                (
                    true,
                    Frame3::new(f.origin, -f.y.into_inner(), f.x.into_inner()),
                ),
                (
                    false,
                    Frame3::new(
                        f.origin,
                        self.tangential(self.theta),
                        self.rev.radial(self.theta),
                    ),
                ),
            ];
            for (start, frame) in caps {
                let frame = frame.expect("cap frame from orthonormal axes");
                let specs: Vec<Vec<CoedgeSpec>> = cap_edges
                    .iter()
                    .map(|edges| {
                        let es = edges[usize::from(!start)]
                            .iter()
                            .map(|e| e.expect("cap edge"));
                        if start {
                            es.map(|e| CoedgeSpec::new(e, true)).collect()
                        } else {
                            es.rev()
                                .map(|e| CoedgeSpec::new(e, false))
                                .collect::<Vec<_>>()
                        }
                    })
                    .collect();
                let face = self
                    .solid
                    .add_face(shell, FaceSurface::plane(frame), true, &specs)?;
                self.history
                    .add(Origin::Cap { start }, EntityRef::Face(face));
            }
        }
        Ok(())
    }

    fn tangential(&self, u: f64) -> Vector3 {
        self.rev.frame.y.into_inner() * u.cos() - self.rev.frame.x.into_inner() * u.sin()
    }

    fn swept_face(
        &mut self,
        shell: ShellId,
        c: &ProfileCurve,
        kind: SweptKind,
        (c_start, c_end): (Option<EdgeId>, Option<EdgeId>),
        (e0, e1): (Option<EdgeId>, Option<EdgeId>),
    ) -> Result<c360_topology::FaceId, KernelError> {
        let seg = c.segment;
        let (p0, p1) = (seg.start(), seg.end());
        let theta = self.theta;

        // Outward direction at the middle of the swept face, for orientation.
        let (mid, tangent) = match seg {
            ProfileSegment::Line { start, end } => (start + (end - start) * 0.5, end - start),
            ProfileSegment::Arc {
                start_angle, sweep, ..
            } => {
                let a = start_angle + sweep / 2.0;
                (
                    seg.point_at(0.5),
                    Vector2::new(-a.sin(), a.cos()) * sweep.signum(),
                )
            }
        };
        let um = theta / 2.0;
        let mid3 = self.rev.at(um, mid);
        let outward = self.rev.radial(um) * tangent.y - self.rev.frame.z.into_inner() * tangent.x;

        if let SweptKind::Planar = kind {
            let h = p0.y;
            let z = if p1.x > p0.x {
                -self.rev.frame.z.into_inner()
            } else {
                self.rev.frame.z.into_inner()
            };
            let frame = Frame3::new(
                self.rev.at(0.0, Point2::new(0.0, h)),
                z,
                self.rev.radial(0.0),
            )
            .expect("planar face frame");
            let loops: Vec<Vec<CoedgeSpec>> = if self.full {
                // Disc or annulus: the circles are separate loops, the larger one outer.
                let mut ls: Vec<(f64, Vec<CoedgeSpec>)> = Vec::new();
                if let Some(e) = c_start {
                    ls.push((p0.x, vec![CoedgeSpec::new(e, true)]));
                }
                if let Some(e) = c_end {
                    ls.push((p1.x, vec![CoedgeSpec::new(e, false)]));
                }
                ls.sort_by(|a, b| b.0.total_cmp(&a.0));
                ls.into_iter().map(|(_, l)| l).collect()
            } else {
                let mut l = Vec::new();
                if let Some(e) = c_start {
                    l.push(CoedgeSpec::new(e, true));
                }
                l.push(CoedgeSpec::new(e1.expect("end-station edge"), true));
                if let Some(e) = c_end {
                    l.push(CoedgeSpec::new(e, false));
                }
                l.push(CoedgeSpec::new(e0.expect("start-station edge"), false));
                vec![l]
            };
            return Ok(self
                .solid
                .add_face(shell, FaceSurface::plane(frame), true, &loops)?);
        }

        // Curved: surface, and the v parameter at each end of the profile curve together
        // with the p-curve direction along profile edges.
        let (surface, v_start, v_end, edge_dv, edge_v0) = match seg {
            ProfileSegment::Line { start, end } if (end.x - start.x).abs() <= self.tol.linear => {
                let s = FaceSurface::Cylinder(Cylinder {
                    frame: self.rev.frame,
                    radius: start.x,
                });
                (s, start.y, end.y, end.y - start.y, start.y)
            }
            ProfileSegment::Line { start, end } => {
                let len = (end - start).norm();
                let s = FaceSurface::Cone(Cone {
                    frame: self.rev.at_height(start.y),
                    radius: start.x,
                    half_angle: (end.x - start.x).atan2(end.y - start.y),
                });
                (s, 0.0, len, len, 0.0)
            }
            ProfileSegment::Arc {
                circle,
                start_angle,
                sweep,
            } => {
                let frame = self.rev.at_height(circle.center.y);
                // An arc centred across the axis (still entirely on the positive side)
                // sweeps the inner part of a self-intersecting torus: a negative major
                // radius in the same formula.
                let s = if circle.center.x.abs() <= self.tol.linear {
                    FaceSurface::Sphere(Sphere {
                        frame,
                        radius: circle.radius,
                    })
                } else {
                    FaceSurface::Torus(Torus {
                        frame,
                        major_radius: circle.center.x,
                        minor_radius: circle.radius,
                    })
                };
                let phi0 = normalize_angle(start_angle);
                // Edge parameter t maps to latitude ±t.
                (s, phi0, phi0 + sweep, sweep.signum(), 0.0)
            }
        };
        let same_sense = surface.normal_near(&mid3).dot(&outward) > 0.0;
        let mut l = Vec::new();
        if let Some(e) = c_start {
            l.push(CoedgeSpec::with_pcurve(e, true, pc(0.0, v_start, 1.0, 0.0)));
        }
        let e1 = e1.expect("end-station edge");
        l.push(CoedgeSpec::with_pcurve(
            e1,
            true,
            pc(theta, edge_v0, 0.0, edge_dv),
        ));
        if let Some(e) = c_end {
            l.push(CoedgeSpec::with_pcurve(e, false, pc(0.0, v_end, 1.0, 0.0)));
        }
        let e0 = e0.expect("start-station edge");
        l.push(CoedgeSpec::with_pcurve(
            e0,
            false,
            pc(0.0, edge_v0, 0.0, edge_dv),
        ));
        Ok(self.solid.add_face(shell, surface, same_sense, &[l])?)
    }
}

/// Angle in `(−π, π]`.
fn normalize_angle(a: f64) -> f64 {
    let r = a.rem_euclid(TAU);
    if r > PI { r - TAU } else { r }
}
