//! Sweep: move a planar profile along a tangent-continuous path.
//!
//! Paths made of lines and arcs, with the profile kept perpendicular to the path, are
//! swept exactly: each segment is an extrusion (line) or a revolution (arc) of the
//! profile where the previous one ended, and the pieces are stitched together along
//! their shared caps, so the result has only planes, cylinders, cones, spheres and tori.
//!
//! Any other path (splines), the parallel orientation along arcs, or a profile those
//! pieces cannot take is swept by skinning copies of the profile placed along the path
//! with rotation-minimising frames, which gives B-spline side faces.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

use c360_core_math::nalgebra::{Matrix3, Rotation3, Unit};
use c360_core_math::{Frame3, Point3, Tolerance, UnitVector3, Vector3};
use c360_geometry::{Circle3, Curve3, NurbsCurve3};
use c360_topology::geom::PCurve;
use c360_topology::{CoedgeSpec, EdgeId, EntityRef, FaceId, LumpId, ShellId, Solid, VertexId};

use crate::loft::{Section, Seg3, skin};
use crate::primitives::Built;
use crate::{Axis, Extent, KernelError, Origin, Profile, ShapeHistory, sweep};

/// One piece of a sweep path.
#[derive(Debug, Clone, PartialEq)]
pub enum PathSegment {
    /// A straight segment.
    Line {
        /// Start point.
        start: Point3,
        /// End point.
        end: Point3,
    },
    /// A circular arc from `start_angle` on `circle`, turning by `sweep` radians about
    /// the circle's normal (negative turns the other way).
    Arc {
        /// The supporting circle.
        circle: Circle3,
        /// Angle of the start point.
        start_angle: f64,
        /// Signed angular extent.
        sweep: f64,
    },
    /// A NURBS curve, followed over its whole domain.
    Curve(Arc<NurbsCurve3>),
}

impl PathSegment {
    fn point(&self, s: f64) -> Point3 {
        match self {
            Self::Line { start, end } => start + (end - start) * s,
            Self::Arc {
                circle,
                start_angle,
                sweep,
            } => circle.point_at(start_angle + sweep * s),
            Self::Curve(c) => {
                let r = c.param_range();
                c.point_at(r.lerp(s))
            }
        }
    }

    fn tangent(&self, s: f64) -> Vector3 {
        let t = match self {
            Self::Line { start, end } => end - start,
            Self::Arc {
                circle,
                start_angle,
                sweep,
            } => circle.eval(start_angle + sweep * s).d1 * sweep.signum(),
            Self::Curve(c) => {
                let r = c.param_range();
                c.eval(r.lerp(s)).d1
            }
        };
        t.try_normalize(1e-300).unwrap_or_else(Vector3::z)
    }

    /// Number of skinning intervals this segment needs.
    fn stations(&self) -> usize {
        match self {
            Self::Line { .. } => 1,
            Self::Arc { sweep, .. } => (sweep.abs() / (PI / 8.0)).ceil().max(2.0) as usize,
            Self::Curve(c) => {
                // Turning of the tangent, sampled densely.
                let n = 64;
                let mut turn = 0.0;
                let mut prev = self.tangent(0.0);
                for i in 1..=n {
                    let t = self.tangent(i as f64 / n as f64);
                    turn += prev.dot(&t).clamp(-1.0, 1.0).acos();
                    prev = t;
                }
                let spans = c.knots().distinct().len().saturating_sub(1);
                ((turn / (PI / 16.0)).ceil() as usize)
                    .max(2 * spans)
                    .clamp(4, 96)
            }
        }
    }
}

/// A sweep path: segments in order, each starting where the previous one ends.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SweepPath {
    /// The segments.
    pub segments: Vec<PathSegment>,
}

/// How the profile turns as it travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SweepOrientation {
    /// Keep the profile at the same angle to the path (it turns with the path).
    #[default]
    Perpendicular,
    /// Keep the profile parallel to where it started (it only translates).
    Parallel,
}

fn invalid<T>(m: impl Into<String>) -> Result<T, KernelError> {
    Err(KernelError::InvalidInput(m.into()))
}

/// Check the path is connected and tangent-continuous; returns whether it is closed.
fn validate(path: &SweepPath, tol: &Tolerance) -> Result<bool, KernelError> {
    let segs = &path.segments;
    if segs.is_empty() {
        return invalid("the sweep path is empty");
    }
    for s in segs {
        if (s.point(1.0) - s.point(0.0)).norm() <= tol.linear
            && !matches!(s, PathSegment::Arc { sweep, .. } if sweep.abs() > 1e-6)
            && !matches!(s, PathSegment::Curve(c) if c.is_closed(tol.linear))
        {
            return invalid("the sweep path has a zero-length piece");
        }
    }
    let joined = |a: &PathSegment, b: &PathSegment| -> Result<(), KernelError> {
        if (a.point(1.0) - b.point(0.0)).norm() > 10.0 * tol.linear {
            return invalid("the sweep path is not connected");
        }
        if a.tangent(1.0).dot(&b.tangent(0.0)) < (2e-3f64).cos() {
            return invalid("the sweep path has a sharp corner; sweeps need a smooth path");
        }
        Ok(())
    };
    for w in segs.windows(2) {
        joined(&w[0], &w[1])?;
    }
    let (first, last) = (&segs[0], &segs[segs.len() - 1]);
    let closed = (last.point(1.0) - first.point(0.0)).norm() <= 10.0 * tol.linear;
    if closed {
        joined(last, first)?;
    }
    Ok(closed)
}

/// Sweep `profile` along `path`.
pub(crate) fn sweep(
    profile: &Profile,
    path: &SweepPath,
    orientation: SweepOrientation,
    tol: &Tolerance,
) -> Result<Built, KernelError> {
    let closed = validate(path, tol)?;
    let exact = path.segments.iter().all(|s| match s {
        PathSegment::Line { .. } => true,
        PathSegment::Arc { .. } => orientation == SweepOrientation::Perpendicular,
        PathSegment::Curve(_) => false,
    });
    if exact {
        match exact_sweep(profile, path, closed, tol) {
            Ok(built) => return Ok(built),
            // A profile the pieces cannot take may still skin.
            Err(e @ (KernelError::Unsupported(_) | KernelError::InvalidInput(_))) => {
                let holes = profile.regions.iter().any(|r| !r.holes.is_empty());
                if holes || profile.regions.len() != 1 || closed {
                    return Err(e);
                }
            }
            Err(e) => return Err(e),
        }
    }
    if closed {
        return Err(KernelError::Unsupported(
            "closed sweep paths need lines and arcs only, with the profile kept perpendicular",
        ));
    }
    skinned_sweep(profile, path, orientation, tol)
}

// ------------------------------------------------------------------------------------
// Exact sweeps
// ------------------------------------------------------------------------------------

/// A rigid motion `p ↦ m (p − from) + to`.
#[derive(Debug, Clone, Copy)]
struct Motion {
    m: Matrix3<f64>,
    from: Point3,
    to: Point3,
}

impl Motion {
    fn identity(at: Point3) -> Self {
        Self {
            m: Matrix3::identity(),
            from: at,
            to: at,
        }
    }

    fn point(&self, p: &Point3) -> Point3 {
        self.to + self.m * (p - self.from)
    }

    fn vector(&self, v: &Vector3) -> Vector3 {
        self.m * v
    }

    fn frame(&self, f: &Frame3) -> Frame3 {
        let u = |v: Vector3| UnitVector3::new_normalize(v);
        Frame3 {
            origin: self.point(&f.origin),
            x: u(self.vector(&f.x)),
            y: u(self.vector(&f.y)),
            z: u(self.vector(&f.z)),
        }
    }

    /// This motion followed by a rotation by `angle` about `axis` through `center`.
    fn then_rotate(&self, center: Point3, axis: Vector3, angle: f64) -> Self {
        let r = Rotation3::from_axis_angle(&Unit::new_normalize(axis), angle).into_inner();
        Self {
            m: r * self.m,
            from: self.from,
            to: center + r * (self.to - center),
        }
    }

    fn then_translate(&self, d: Vector3) -> Self {
        Self {
            to: self.to + d,
            ..*self
        }
    }
}

fn exact_sweep(
    profile: &Profile,
    path: &SweepPath,
    closed: bool,
    tol: &Tolerance,
) -> Result<Built, KernelError> {
    let start = path.segments[0].point(0.0);
    let mut motion = Motion::identity(start);
    let mut pieces = Vec::with_capacity(path.segments.len());
    for seg in &path.segments {
        let placed = Profile {
            plane: motion.frame(&profile.plane),
            regions: profile.regions.clone(),
        };
        match seg {
            PathSegment::Line { start, end } => {
                let d = end - start;
                let dir = UnitVector3::new_normalize(d);
                let piece = sweep::extrude(
                    &placed,
                    &Extent::Distance {
                        dir,
                        distance: d.norm(),
                    },
                    tol,
                )?;
                pieces.push(piece);
                motion = motion.then_translate(d);
            }
            PathSegment::Arc { circle, sweep, .. } => {
                let z = circle.frame.z.into_inner() * sweep.signum();
                let axis = Axis {
                    origin: circle.frame.origin,
                    direction: UnitVector3::new_normalize(z),
                };
                let piece =
                    sweep::revolve(&placed, &axis, sweep.abs(), tol).map_err(|e| match e {
                        KernelError::InvalidInput(m) if m.contains("axis") => {
                            KernelError::InvalidInput(
                                "the profile must be perpendicular to the path where it curves"
                                    .into(),
                            )
                        }
                        other => other,
                    })?;
                pieces.push(piece);
                motion = motion.then_rotate(circle.frame.origin, z, sweep.abs());
            }
            PathSegment::Curve(_) => unreachable!("exact sweeps have no splines"),
        }
    }
    stitch(pieces, closed, tol)
}

/// Faces with a given origin in a piece's history.
fn faces_from(b: &Built, origin: Origin) -> Vec<FaceId> {
    b.history
        .generated_from(origin)
        .filter_map(|e| match e {
            EntityRef::Face(f) => Some(f),
            _ => None,
        })
        .collect()
}

fn face_center(s: &Solid, f: FaceId) -> Point3 {
    let pts: Vec<Point3> = s
        .face(f)
        .loops
        .iter()
        .flat_map(|&l| s.loop_vertices(l))
        .map(|v| s.vertex(v).point)
        .collect();
    let mut sum = Vector3::zeros();
    for p in &pts {
        sum += p.coords;
    }
    Point3::from(sum / pts.len().max(1) as f64)
}

fn edge_mid(s: &Solid, e: EdgeId) -> Point3 {
    let e = s.edge(e);
    e.curve.point_at(0.5 * (e.t_start + e.t_end))
}

/// How a piece's edge maps onto the output edge it is stitched to: output parameter
/// `a + b·t` for piece parameter `t`.
#[derive(Debug, Clone, Copy)]
struct EdgeMap {
    edge: EdgeId,
    a: f64,
    b: f64,
}

/// Pair the edges of cap `fa` (in `sa`) with those of cap `fb` (in `sb`).
fn pair_cap_edges(
    sa: &Solid,
    fa: FaceId,
    sb: &Solid,
    fb: FaceId,
    tol: f64,
) -> Result<Vec<(EdgeId, EdgeId)>, KernelError> {
    let ea = sa.face_edges(fa);
    let eb = sb.face_edges(fb);
    if ea.len() != eb.len() {
        return Err(KernelError::Failed {
            op: "sweep",
            stage: "stitch",
            reason: "the pieces' caps do not match".into(),
            at: Some(face_center(sa, fa)),
        });
    }
    let mut out = Vec::with_capacity(ea.len());
    for &a in &ea {
        let ma = edge_mid(sa, a);
        let (pa0, pa1) = (
            sa.vertex(sa.edge(a).start).point,
            sa.vertex(sa.edge(a).end).point,
        );
        let b = eb.iter().copied().find(|&b| {
            let (pb0, pb1) = (
                sb.vertex(sb.edge(b).start).point,
                sb.vertex(sb.edge(b).end).point,
            );
            let ends = ((pa0 - pb0).norm() <= tol && (pa1 - pb1).norm() <= tol)
                || ((pa0 - pb1).norm() <= tol && (pa1 - pb0).norm() <= tol);
            ends && (edge_mid(sb, b) - ma).norm() <= tol
        });
        match b {
            Some(b) => out.push((a, b)),
            None => {
                return Err(KernelError::Failed {
                    op: "sweep",
                    stage: "stitch",
                    reason: "an edge of a cap has no partner".into(),
                    at: Some(ma),
                });
            }
        }
    }
    Ok(out)
}

/// Join swept pieces along their shared caps (and the last to the first when `closed`).
fn stitch(pieces: Vec<Built>, closed: bool, tol: &Tolerance) -> Result<Built, KernelError> {
    let match_tol = 100.0 * tol.linear;
    let n = pieces.len();
    // For each joint k (between piece k−1 and k, and n → 0 when closed): pairs of
    // (end cap of k−1, start cap of k).
    let joint = |k: usize| -> Result<Vec<(FaceId, FaceId)>, KernelError> {
        let (prev, next) = (&pieces[(k + n - 1) % n], &pieces[k % n]);
        let ends = faces_from(prev, Origin::Cap { start: false });
        let starts = faces_from(next, Origin::Cap { start: true });
        ends.iter()
            .map(|&e| {
                let c = face_center(&prev.solid, e);
                starts
                    .iter()
                    .copied()
                    .find(|&s| (face_center(&next.solid, s) - c).norm() <= match_tol)
                    .map(|s| (e, s))
                    .ok_or_else(|| KernelError::Failed {
                        op: "sweep",
                        stage: "stitch",
                        reason: "consecutive pieces do not meet".into(),
                        at: Some(c),
                    })
            })
            .collect()
    };
    let mut joints: Vec<Vec<(FaceId, FaceId)>> = vec![Vec::new(); n];
    for (k, j) in joints.iter_mut().enumerate().skip(1) {
        *j = joint(k)?;
    }
    if closed {
        joints[0] = joint(n)?;
    }
    let mut out = Solid::new();
    let mut history = ShapeHistory::default();
    // Output edge and vertex of every piece entity, and the shell of every piece lump.
    let mut edge_maps: Vec<HashMap<EdgeId, EdgeMap>> = vec![HashMap::new(); n];
    let mut vert_maps: Vec<HashMap<VertexId, VertexId>> = vec![HashMap::new(); n];
    let mut shells: Vec<HashMap<LumpId, ShellId>> = vec![HashMap::new(); n];
    let skip_start: Vec<Vec<FaceId>> = joints
        .iter()
        .map(|j| j.iter().map(|p| p.1).collect())
        .collect();
    let mut skip_end: Vec<Vec<FaceId>> = vec![Vec::new(); n];
    for (k, j) in joints.iter().enumerate() {
        if k > 0 || closed {
            skip_end[(k + n - 1) % n] = j.iter().map(|p| p.0).collect();
        }
    }
    let lump_of = |s: &Solid, f: FaceId| s.shell(s.face(f).shell).lump;
    // The closing joint's edges come from piece 0, but piece 0 is copied before the
    // last piece, so its start-cap edges are seeded on the last piece once it is reached.
    for k in 0..n {
        let piece = &pieces[k];
        // Seed the stitched edges from the previous piece.
        let seeds: Vec<(usize, FaceId, FaceId, bool)> = if k > 0 {
            joints[k]
                .iter()
                .map(|&(e, s)| (k - 1, e, s, true))
                .collect()
        } else {
            Vec::new()
        };
        let closing: Vec<(usize, FaceId, FaceId, bool)> = if closed && k == n - 1 && n > 1 {
            // Last piece's end cap meets piece 0's start cap.
            joints[0].iter().map(|&(e, s)| (0, s, e, false)).collect()
        } else {
            Vec::new()
        };
        for (other, of, mine, mine_is_start) in seeds.into_iter().chain(closing) {
            let (os, ms) = (&pieces[other].solid, &piece.solid);
            if mine_is_start {
                let shell = shells[other][&lump_of(os, of)];
                shells[k].insert(lump_of(ms, mine), shell);
            }
            for (oe, me) in pair_cap_edges(os, of, ms, mine, match_tol)? {
                let target = edge_maps[other][&oe];
                let o = os.edge(oe);
                let m = ms.edge(me);
                let (o0, o1) = (os.vertex(o.start).point, os.vertex(o.end).point);
                let (m0, m1) = (ms.vertex(m.start).point, ms.vertex(m.end).point);
                let b = if o.start != o.end {
                    if (o0 - m0).norm() <= match_tol && (o1 - m1).norm() <= match_tol {
                        1.0
                    } else {
                        -1.0
                    }
                } else {
                    // Closed edges must start at the same point; compare a point just
                    // after the start to tell their directions apart.
                    if (o0 - m0).norm() > match_tol {
                        return Err(KernelError::Unsupported(
                            "sweeping a circle whose seam moves along the path",
                        ));
                    }
                    let ahead = |e: &c360_topology::Edge| {
                        e.curve.point_at(e.t_start + 1e-2 * (e.t_end - e.t_start))
                    };
                    let far = |e: &c360_topology::Edge| {
                        e.curve.point_at(e.t_end - 1e-2 * (e.t_end - e.t_start))
                    };
                    if (ahead(o) - ahead(m)).norm() < (ahead(o) - far(m)).norm() {
                        1.0
                    } else {
                        -1.0
                    }
                };
                // Output parameter at my start: the other edge's start when the same way.
                let out_t_at_my_start = if b > 0.0 {
                    target.a + target.b * o.t_start
                } else {
                    target.a + target.b * o.t_end
                };
                let a = out_t_at_my_start - b * target.b * m.t_start;
                edge_maps[k].insert(
                    me,
                    EdgeMap {
                        edge: target.edge,
                        a,
                        b: b * target.b,
                    },
                );
                let (ov0, ov1) = (vert_maps[other][&o.start], vert_maps[other][&o.end]);
                let (mv0, mv1) = if b > 0.0 { (ov0, ov1) } else { (ov1, ov0) };
                vert_maps[k].insert(m.start, mv0);
                vert_maps[k].insert(m.end, mv1);
            }
        }
        // Copy every face but the stitched caps.
        let mut face_map: HashMap<FaceId, FaceId> = HashMap::new();
        for (f, face) in piece.solid.faces() {
            if skip_start[k].contains(&f) || skip_end[k].contains(&f) {
                continue;
            }
            let lump = lump_of(&piece.solid, f);
            let shell = match shells[k].get(&lump) {
                Some(s) => *s,
                None => {
                    let l = out.add_lump();
                    let s = out.add_shell(l);
                    shells[k].insert(lump, s);
                    s
                }
            };
            let surface = piece
                .solid
                .face_surface(f)
                .ok_or_else(|| KernelError::InvalidInput("a face has no surface".into()))?;
            let mut loops = Vec::new();
            for &l in &face.loops {
                let mut lp = Vec::new();
                for c in piece.solid.loop_coedges(l) {
                    let co = piece.solid.coedge(c);
                    let em = match edge_maps[k].get(&co.edge) {
                        Some(m) => *m,
                        None => {
                            let e = piece.solid.edge(co.edge);
                            let mut vert = |v: VertexId, out: &mut Solid| {
                                *vert_maps[k]
                                    .entry(v)
                                    .or_insert_with(|| out.add_vertex(piece.solid.vertex(v).point))
                            };
                            let (a, b) = (vert(e.start, &mut out), vert(e.end, &mut out));
                            let ne = out.add_edge(e.curve.clone(), e.t_start, e.t_end, a, b)?;
                            let m = EdgeMap {
                                edge: ne,
                                a: 0.0,
                                b: 1.0,
                            };
                            edge_maps[k].insert(co.edge, m);
                            m
                        }
                    };
                    // uv(t_out) = pc((t_out − a) / b).
                    let pcurve = match &co.pcurve {
                        None => None,
                        Some(_) if em.a == 0.0 && em.b == 1.0 => co.pcurve.clone(),
                        Some(PCurve::Linear { origin, dir }) => Some(PCurve::Linear {
                            origin: origin - dir * (em.a / em.b),
                            dir: dir / em.b,
                        }),
                        Some(PCurve::Spline(_)) => {
                            return Err(KernelError::Unsupported(
                                "stitching swept faces with spline p-curves",
                            ));
                        }
                    };
                    lp.push(CoedgeSpec {
                        edge: em.edge,
                        forward: co.forward == (em.b > 0.0),
                        pcurve,
                    });
                }
                if !lp.is_empty() {
                    loops.push(lp);
                }
            }
            let nf = out.add_face(shell, surface, face.same_sense, &loops)?;
            face_map.insert(f, nf);
        }
        for (origin, e) in &piece.history.generated {
            let mapped = match e {
                EntityRef::Face(f) => face_map.get(f).map(|f| EntityRef::Face(*f)),
                EntityRef::Edge(x) => edge_maps[k].get(x).map(|m| EntityRef::Edge(m.edge)),
                EntityRef::Vertex(v) => vert_maps[k].get(v).map(|v| EntityRef::Vertex(*v)),
            };
            if let Some(m) = mapped
                && !history.generated.contains(&(*origin, m))
            {
                history.generated.push((*origin, m));
            }
        }
    }
    Ok(Built {
        solid: out,
        history,
    })
}

// ------------------------------------------------------------------------------------
// Skinned sweeps
// ------------------------------------------------------------------------------------

fn place(seg: &Seg3, m: &Motion) -> Seg3 {
    match *seg {
        Seg3::Line(a, b) => Seg3::Line(m.point(&a), m.point(&b)),
        Seg3::Arc {
            center,
            x,
            y,
            radius,
            sweep,
        } => Seg3::Arc {
            center: m.point(&center),
            x: m.vector(&x),
            y: m.vector(&y),
            radius,
            sweep,
        },
    }
}

fn skinned_sweep(
    profile: &Profile,
    path: &SweepPath,
    orientation: SweepOrientation,
    tol: &Tolerance,
) -> Result<Built, KernelError> {
    let mut base = Section::from_profile(profile, tol)?;
    let t0 = path.segments[0].tangent(0.0);
    let along = base.plane.z.dot(&t0);
    if along.abs() < 1e-3 {
        return invalid("the profile must cross the path, not lie along it");
    }
    if along < 0.0 {
        base.reverse();
    }
    let start = path.segments[0].point(0.0);
    // Stations along the path with rotation-minimising frames (double reflection).
    let mut stations: Vec<(Point3, Vector3)> = vec![(start, t0)];
    for seg in &path.segments {
        let n = seg.stations();
        for i in 1..=n {
            let s = i as f64 / n as f64;
            stations.push((seg.point(s), seg.tangent(s)));
        }
    }
    let r0 = {
        let x = base.plane.x.into_inner();
        let r = x - t0 * x.dot(&t0);
        r.try_normalize(1e-9).unwrap_or_else(|| {
            t0.cross(&Vector3::z())
                .try_normalize(1e-9)
                .unwrap_or_else(Vector3::x)
        })
    };
    let frame0 = Matrix3::from_columns(&[r0, t0.cross(&r0), t0]);
    let mut r = r0;
    let mut sections = Vec::with_capacity(stations.len());
    for (i, &(p, t)) in stations.iter().enumerate() {
        if i > 0 {
            let (p_prev, t_prev) = stations[i - 1];
            let v1 = p - p_prev;
            let c1 = v1.dot(&v1);
            if c1 > 1e-24 {
                let rl = r - v1 * (2.0 / c1 * v1.dot(&r));
                let tl = t_prev - v1 * (2.0 / c1 * v1.dot(&t_prev));
                let v2 = t - tl;
                let c2 = v2.dot(&v2);
                r = if c2 > 1e-24 {
                    rl - v2 * (2.0 / c2 * v2.dot(&rl))
                } else {
                    rl
                };
            }
            r = (r - t * r.dot(&t)).normalize();
        }
        let m = match orientation {
            SweepOrientation::Perpendicular => {
                Matrix3::from_columns(&[r, t.cross(&r), t]) * frame0.transpose()
            }
            SweepOrientation::Parallel => Matrix3::identity(),
        };
        let motion = Motion {
            m,
            from: start,
            to: p,
        };
        let curves = base
            .curves
            .iter()
            .map(|(c, tag)| (place(c, &motion), *tag))
            .collect();
        let mut plane = motion.frame(&base.plane);
        if orientation == SweepOrientation::Parallel && plane.z.dot(&t) <= 1e-3 {
            return invalid("with parallel orientation the profile ends up along the path");
        }
        plane.origin = motion.point(&base.plane.origin);
        sections.push(Section::new(curves, plane));
    }
    skin(sections, tol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motions_compose() {
        let m = Motion::identity(Point3::origin())
            .then_translate(Vector3::x())
            .then_rotate(Point3::origin(), Vector3::z(), PI / 2.0);
        let p = m.point(&Point3::new(1.0, 0.0, 0.0));
        assert!((p - Point3::new(0.0, 2.0, 0.0)).norm() < 1e-12);
    }
}
