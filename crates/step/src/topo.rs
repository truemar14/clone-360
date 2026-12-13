//! Conversion between [`BrepExchange`] and `c360_topology::Solid`.
//!
//! Export ([`exchange_from_bodies`]) is direct: topology entities map one to one onto
//! exchange entities, and each lump becomes one manifold solid.
//!
//! Import ([`bodies_from_exchange`]) rebuilds topology face by face. The exchange model
//! has no parameter-space curves, so every coedge on a curved face gets a p-curve
//! computed here: the edge is sampled, each sample is inverted on the surface, periodic
//! parameters are unwrapped continuously around the loop (so seam edges used twice get
//! `u = 0` on one side and `u = 2π` on the other), and the result is stored as an affine
//! map when it is one and as an interpolating spline otherwise. Assemblies are flattened:
//! every placed instance of a part becomes its own body, moved into place.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use c360_core_math::{Frame3, Interval, Point2, Point3, Rigid3, Similarity3, Vector2, Vector3};
use c360_geometry::{Circle3, Curve3, Ellipse3, KnotVector, NurbsCurve2, NurbsCurve3};
use c360_topology::geom::{
    Cone, Cylinder, EdgeCurve, FaceSurface, PCurve, Plane, SamplingTolerance, Sphere, Torus,
};
use c360_topology::{CoedgeSpec, Solid as TopoSolid};

use crate::StepError;
use crate::brep::*;

/// A body to export: its name, solid and optional colour.
#[derive(Debug, Clone, Copy)]
pub struct BodyRef<'a> {
    /// Body name, written as the solid's name.
    pub name: &'a str,
    /// The geometry.
    pub solid: &'a TopoSolid,
    /// Display colour.
    pub color: Option<Rgb>,
}

/// An imported body: one placed instance of one exchange solid.
#[derive(Debug, Clone)]
pub struct ImportedBody {
    /// Body name: the solid's own name, else its product's name.
    pub name: String,
    /// The geometry, already moved to its place in the assembly.
    pub solid: TopoSolid,
    /// Colour from the file (the body's, or the first styled face's).
    pub color: Option<Rgb>,
}

/// What [`bodies_from_exchange`] returns.
#[derive(Debug, Clone, Default)]
pub struct ImportResult {
    /// Bodies that converted.
    pub bodies: Vec<ImportedBody>,
    /// Bodies that could not be converted, and why.
    pub warnings: Vec<String>,
}

// ----- export --------------------------------------------------------------------------

/// One product named `product_name` holding every body (each lump of a multi-lump body
/// becomes its own solid).
pub fn exchange_from_bodies(
    product_name: &str,
    bodies: &[BodyRef<'_>],
) -> Result<BrepExchange, StepError> {
    let mut out = BrepExchange::default();
    let mut solids = Vec::new();
    for body in bodies {
        let lumps = body.solid.lump_count();
        for (k, (_, lump)) in body.solid.lumps().enumerate() {
            let name = if lumps > 1 {
                format!("{} ({})", body.name, k + 1)
            } else {
                body.name.to_string()
            };
            let mut ex = Exporter::new(body.solid, &mut out);
            let mut shells = Vec::new();
            for &sh in &lump.shells {
                shells.push(ex.shell(sh)?);
            }
            let Some((&outer, voids)) = shells.split_first() else {
                continue;
            };
            solids.push(out.add_solid(Solid {
                name,
                kind: SolidKind::Manifold {
                    outer,
                    voids: voids.to_vec(),
                },
                color: body.color,
            }));
        }
    }
    if solids.is_empty() {
        return Err(StepError::Invalid("nothing to write: no bodies".into()));
    }
    out.add_product(Product {
        id: product_name.to_string(),
        name: product_name.to_string(),
        description: String::new(),
        solids,
    });
    Ok(out)
}

struct Exporter<'a> {
    s: &'a TopoSolid,
    out: &'a mut BrepExchange,
    vertices: HashMap<c360_topology::VertexId, VertexId>,
    edges: HashMap<c360_topology::EdgeId, EdgeId>,
}

fn frame_of(f: &Frame3) -> Frame {
    Frame {
        origin: f.origin,
        z: f.z.into_inner(),
        x: f.x.into_inner(),
    }
}

impl<'a> Exporter<'a> {
    fn new(s: &'a TopoSolid, out: &'a mut BrepExchange) -> Self {
        Self {
            s,
            out,
            vertices: HashMap::new(),
            edges: HashMap::new(),
        }
    }

    fn vertex(&mut self, v: c360_topology::VertexId) -> VertexId {
        if let Some(x) = self.vertices.get(&v) {
            return *x;
        }
        let x = self.out.add_vertex(self.s.vertex(v).point);
        self.vertices.insert(v, x);
        x
    }

    fn edge(&mut self, e: c360_topology::EdgeId) -> Result<EdgeId, StepError> {
        if let Some(x) = self.edges.get(&e) {
            return Ok(*x);
        }
        let edge = self.s.edge(e);
        let curve = match &edge.curve {
            EdgeCurve::Line(l) => Curve::Line {
                origin: l.origin,
                direction: l
                    .direction
                    .try_normalize(0.0)
                    .ok_or_else(|| StepError::Invalid("edge on a zero-length line".into()))?,
            },
            EdgeCurve::Circle(c) => Curve::Circle {
                frame: frame_of(&c.frame),
                radius: c.radius,
            },
            EdgeCurve::Ellipse(c) => Curve::Ellipse {
                frame: frame_of(&c.frame),
                semi_axis_1: c.major_radius,
                semi_axis_2: c.minor_radius,
            },
            EdgeCurve::Nurbs(c) => Curve::BSpline(bspline_curve_of(c)),
        };
        let curve = self.out.add_curve(curve);
        let (start, end) = (self.vertex(edge.start), self.vertex(edge.end));
        let x = self.out.add_edge(Edge {
            start,
            end,
            curve,
            same_sense: true,
        });
        self.edges.insert(e, x);
        Ok(x)
    }

    fn shell(&mut self, sh: c360_topology::ShellId) -> Result<ShellId, StepError> {
        let mut faces = Vec::new();
        for &f in &self.s.shell(sh).faces {
            faces.push((self.face(f)?, true));
        }
        Ok(self.out.add_shell(Shell {
            faces,
            closed: true,
        }))
    }

    fn face(&mut self, f: c360_topology::FaceId) -> Result<FaceId, StepError> {
        let face = self.s.face(f);
        let surface = face
            .surface
            .clone()
            .ok_or_else(|| StepError::Invalid(format!("face {f:?} has no surface geometry")))?;
        let mut same_sense = face.same_sense;
        let surface = match &surface {
            FaceSurface::Plane(p) => Surface::Plane {
                frame: frame_of(&p.frame),
            },
            FaceSurface::Cylinder(c) => Surface::Cylinder {
                frame: frame_of(&c.frame),
                radius: c.radius,
            },
            FaceSurface::Cone(c) => {
                let (sa, ca) = c.half_angle.sin_cos();
                let ratio = sa / ca;
                let (z, alpha) = if ratio >= 0.0 {
                    (c.frame.z.into_inner(), ratio.atan())
                } else {
                    (-c.frame.z.into_inner(), (-ratio).atan())
                };
                let frame = Frame::new(c.frame.origin, z, Some(c.frame.x.into_inner()))
                    .ok_or_else(|| StepError::Invalid("degenerate cone frame".into()))?;
                // STEP's cone normal points away from the axis; ours follows ∂u × ∂v, which
                // differs for obtuse half-angles.
                let ours = radial_normal_sign(c);
                if !ours {
                    same_sense = !same_sense;
                }
                Surface::Cone {
                    frame,
                    radius: c.radius,
                    semi_angle: alpha,
                }
            }
            FaceSurface::Sphere(s) => Surface::Sphere {
                frame: frame_of(&s.frame),
                radius: s.radius,
            },
            FaceSurface::Torus(t) => Surface::Torus {
                frame: frame_of(&t.frame),
                major_radius: t.major_radius,
                minor_radius: t.minor_radius,
            },
        };
        let surface = self.out.add_surface(surface);
        let mut bounds = Vec::new();
        for (i, &l) in face.loops.iter().enumerate() {
            let coedges = self.s.loop_coedges(l);
            let lp = if coedges.is_empty() {
                match self.s.loop_(l).vertex {
                    Some(v) => Loop::Vertex(self.vertex(v)),
                    None => continue,
                }
            } else {
                let mut oes = Vec::with_capacity(coedges.len());
                for c in coedges {
                    let co = self.s.coedge(c);
                    oes.push(OrientedEdge {
                        edge: self.edge(co.edge)?,
                        forward: co.forward,
                    });
                }
                Loop::Edges(oes)
            };
            bounds.push(FaceBound {
                r#loop: lp,
                orientation: true,
                outer: i == 0,
            });
        }
        Ok(self.out.add_face(Face {
            surface,
            same_sense,
            bounds,
            name: String::new(),
            color: None,
        }))
    }
}

/// Whether our cone's natural normal points away from the axis on its usable nappe (it
/// does unless the half-angle is obtuse).
fn radial_normal_sign(c: &Cone) -> bool {
    c.half_angle.cos() >= 0.0
}

fn bspline_curve_of(c: &NurbsCurve3) -> BSplineCurve {
    let distinct = c.knots().distinct();
    BSplineCurve {
        degree: c.degree() as u32,
        control_points: c
            .control_points()
            .iter()
            .map(|p| Point3::from(*p))
            .collect(),
        weights: if c.is_rational() {
            c.weights().to_vec()
        } else {
            Vec::new()
        },
        knots: distinct.iter().map(|(k, _)| *k).collect(),
        multiplicities: distinct.iter().map(|(_, m)| *m as u32).collect(),
        closed: c.is_closed(1e-9),
    }
}

// ----- import --------------------------------------------------------------------------

/// Convert every placed solid of `b` into a topology solid. Solids that fail to convert
/// are reported in [`ImportResult::warnings`] and skipped.
pub fn bodies_from_exchange(b: &BrepExchange) -> ImportResult {
    let mut result = ImportResult::default();
    let mut converted: HashMap<SolidId, Result<TopoSolid, String>> = HashMap::new();
    // Placed instances: (solid, placement, product name), depth-first from the roots.
    let mut instances: Vec<(SolidId, Rigid3, String)> = Vec::new();
    let roots = b.root_products();
    let mut stack: Vec<(ProductId, Rigid3, usize)> = roots
        .iter()
        .rev()
        .map(|p| (*p, Rigid3::identity(), 0))
        .collect();
    while let Some((p, place, depth)) = stack.pop() {
        if depth > 64 {
            result
                .warnings
                .push("assembly nesting deeper than 64 levels; stopped there".into());
            continue;
        }
        let product = &b.products[p.index()];
        for s in &product.solids {
            instances.push((*s, place, product.name.clone()));
        }
        for o in b.occurrences.iter().rev().filter(|o| o.parent == p) {
            stack.push((o.child, place * o.placement, depth + 1));
        }
    }
    if b.products.is_empty() {
        for i in 0..b.solids.len() {
            instances.push((SolidId(i as u32), Rigid3::identity(), String::new()));
        }
    }
    let mut name_count: HashMap<String, usize> = HashMap::new();
    for (sid, place, product_name) in instances {
        let solid = &b.solids[sid.index()];
        let conv = converted
            .entry(sid)
            .or_insert_with(|| solid_from_exchange(b, sid).map_err(|e| e.to_string()));
        let base = if !solid.name.is_empty() {
            solid.name.clone()
        } else if !product_name.is_empty() {
            product_name
        } else {
            "Body".into()
        };
        match conv {
            Ok(topo) => {
                let mut topo = topo.clone();
                if place != Rigid3::identity()
                    && let Err(e) = topo.transform(&Similarity3::from_isometry(place, 1.0))
                {
                    result.warnings.push(format!("{base}: {e}"));
                    continue;
                }
                let n = name_count.entry(base.clone()).or_insert(0);
                *n += 1;
                let name = if *n > 1 {
                    format!("{base} ({n})")
                } else {
                    base
                };
                let color = solid.color.or_else(|| first_face_color(b, solid));
                result.bodies.push(ImportedBody {
                    name,
                    solid: topo,
                    color,
                });
            }
            Err(e) => result
                .warnings
                .push(format!("{base} was not imported: {e}")),
        }
    }
    result
}

fn first_face_color(b: &BrepExchange, s: &Solid) -> Option<Rgb> {
    let shells: Vec<ShellId> = match &s.kind {
        SolidKind::Manifold { outer, .. } => vec![*outer],
        SolidKind::Surfaces { shells } => shells.clone(),
    };
    shells
        .iter()
        .flat_map(|sh| b.shells[sh.index()].faces.iter())
        .find_map(|(f, _)| b.faces[f.index()].color)
}

/// Convert one exchange solid (in its product's coordinates) to a topology solid.
///
/// Faces on periodic surfaces that STEP describes without seam edges (full spheres and
/// tori, cylinders bounded by two circles, cones and sphere caps bounded by one circle)
/// get seams first; see [`crate::heal`].
pub fn solid_from_exchange(b: &BrepExchange, sid: SolidId) -> Result<TopoSolid, StepError> {
    let healed;
    let mut b = b;
    if crate::heal::needs_healing(b, sid)? {
        let mut h = b.clone();
        crate::heal::heal_solid(&mut h, sid)?;
        healed = h;
        b = &healed;
    }
    let solid = &b.solids[sid.index()];
    let mut imp = Importer {
        b,
        s: TopoSolid::new(),
        vertices: HashMap::new(),
        edges: HashMap::new(),
    };
    let shells: Vec<ShellId> = match &solid.kind {
        SolidKind::Manifold { outer, voids } => std::iter::once(*outer)
            .chain(voids.iter().copied())
            .collect(),
        SolidKind::Surfaces { shells } => shells.clone(),
    };
    let lump = imp.s.add_lump();
    for sh in shells {
        let tsh = imp.s.add_shell(lump);
        for &(f, orient) in &b.shells[sh.index()].faces {
            imp.face(tsh, f, orient)
                .map_err(|e| StepError::Invalid(format!("face {}: {e}", f.0)))?;
        }
    }
    Ok(imp.s)
}

struct Importer<'a> {
    b: &'a BrepExchange,
    s: TopoSolid,
    vertices: HashMap<VertexId, c360_topology::VertexId>,
    edges: HashMap<EdgeId, c360_topology::EdgeId>,
}

pub(crate) fn frame3(f: &Frame) -> Result<Frame3, StepError> {
    Frame3::new(f.origin, f.z, f.x).ok_or_else(|| StepError::Invalid("degenerate placement".into()))
}

/// A periodic parameter wrapped to lie within half a period of `reference`.
pub(crate) fn unwrap(value: f64, reference: f64, period: f64) -> f64 {
    value + ((reference - value) / period).round() * period
}

/// The kernel curve of an exchange edge and the parameter range from its start vertex to
/// its end vertex.
pub(crate) fn edge_geometry(
    b: &BrepExchange,
    e: EdgeId,
) -> Result<(EdgeCurve, f64, f64), StepError> {
    let edge = &b.edges[e.index()];
    let (p0, p1) = (b.vertices[edge.start.index()], b.vertices[edge.end.index()]);
    let closed = edge.start == edge.end || (p1 - p0).norm() < 1e-9;
    Ok(match &b.curves[edge.curve.index()] {
        Curve::Line { .. } => {
            if closed {
                return Err(StepError::Invalid("closed straight edge".into()));
            }
            (EdgeCurve::line_between(p0, p1), 0.0, 1.0)
        }
        Curve::Circle { frame, radius } => {
            let mut f = frame3(frame)?;
            if !edge.same_sense {
                f = f.flipped_keep_x();
            }
            let c = Circle3::new(f, *radius).map_err(|e| StepError::Invalid(e.to_string()))?;
            let (t0, t1) = periodic_range(c.angle_of(&p0), c.angle_of(&p1), closed);
            (EdgeCurve::Circle(c), t0, t1)
        }
        Curve::Ellipse {
            frame,
            semi_axis_1,
            semi_axis_2,
        } => {
            let mut f = frame3(frame)?;
            if !edge.same_sense {
                f = f.flipped_keep_x();
            }
            let c = Ellipse3::new(f, *semi_axis_1, *semi_axis_2)
                .map_err(|e| StepError::Invalid(e.to_string()))?;
            let dom = Interval::new(0.0, TAU);
            let a0 = c.closest_point(&p0, dom).t;
            let a1 = c.closest_point(&p1, dom).t;
            let (t0, t1) = periodic_range(a0, a1, closed);
            (EdgeCurve::Ellipse(c), t0, t1)
        }
        Curve::BSpline(bs) => {
            let mut c = nurbs_curve(bs)?;
            if !edge.same_sense {
                c = c.reversed();
            }
            let dom = c.param_range();
            let (t0, t1) = if closed {
                let start = Point3::from(c.point(dom.min));
                if (start - p0).norm() > 1e-4 * (1.0 + p0.coords.norm()) {
                    return Err(StepError::Unsupported(
                        "closed B-spline edges whose vertex is not at the curve's end".into(),
                    ));
                }
                (dom.min, dom.max)
            } else {
                (c.closest_point(&p0, dom).t, c.closest_point(&p1, dom).t)
            };
            if t1 <= t0 {
                return Err(StepError::Invalid(
                    "B-spline edge vertices are out of order on their curve".into(),
                ));
            }
            (EdgeCurve::Nurbs(Arc::new(c)), t0, t1)
        }
        Curve::Unsupported { type_name } => {
            return Err(StepError::Unsupported(format!("{type_name} edges")));
        }
    })
}

/// The kernel surface of an exchange surface.
pub(crate) fn face_surface(b: &BrepExchange, s: SurfaceId) -> Result<FaceSurface, StepError> {
    Ok(match &b.surfaces[s.index()] {
        Surface::Plane { frame } => FaceSurface::Plane(Plane {
            frame: frame3(frame)?,
        }),
        Surface::Cylinder { frame, radius } => FaceSurface::Cylinder(Cylinder {
            frame: frame3(frame)?,
            radius: *radius,
        }),
        Surface::Cone {
            frame,
            radius,
            semi_angle,
        } => FaceSurface::Cone(Cone {
            frame: frame3(frame)?,
            radius: *radius,
            half_angle: *semi_angle,
        }),
        Surface::Sphere { frame, radius } => FaceSurface::Sphere(Sphere {
            frame: frame3(frame)?,
            radius: *radius,
        }),
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
        } => FaceSurface::Torus(Torus {
            frame: frame3(frame)?,
            major_radius: *major_radius,
            minor_radius: *minor_radius,
        }),
        Surface::BSpline(_) => {
            return Err(StepError::Unsupported("B-spline surfaces".into()));
        }
        Surface::LinearExtrusion { .. } => {
            return Err(StepError::Unsupported(
                "surfaces of linear extrusion".into(),
            ));
        }
        Surface::Revolution { .. } => {
            return Err(StepError::Unsupported("surfaces of revolution".into()));
        }
        Surface::Unsupported { type_name } => {
            return Err(StepError::Unsupported(type_name.clone()));
        }
    })
}

/// Whether `u` (and `v`) of a surface are angles.
pub(crate) fn periodicity(surface: &FaceSurface) -> (bool, bool) {
    match surface {
        FaceSurface::Plane(_) => (false, false),
        FaceSurface::Cylinder(_) | FaceSurface::Cone(_) | FaceSurface::Sphere(_) => (true, false),
        FaceSurface::Torus(_) => (true, true),
    }
}

/// One coedge's samples in loop order: `(edge parameter, uv, at a pole or apex)`.
type Samples = Vec<(f64, Point2, bool)>;

/// Sample the coedges of a loop on `surface` in loop order, each unwrapped continuously
/// along itself, with poles and apexes given the angle of their nearest regular sample.
pub(crate) fn sample_loop(
    surface: &FaceSurface,
    curves: &[(EdgeCurve, f64, f64, Point3, Point3)],
    forward: &[bool],
) -> Vec<Samples> {
    let (up, vp) = periodicity(surface);
    let mut out = Vec::with_capacity(curves.len());
    for ((curve, t0, t1, p0, p1), &fw) in curves.iter().zip(forward) {
        let n = pcurve_samples(curve, *t0, *t1);
        let mut pts: Samples = (0..=n)
            .map(|i| {
                let t = t0 + (t1 - t0) * i as f64 / n as f64;
                let p = match i {
                    0 => *p0,
                    i if i == n => *p1,
                    _ => curve.point_at(t),
                };
                (t, surface.param_of(&p), is_singular(surface, &p))
            })
            .collect();
        // Continuity along the edge.
        for i in 1..pts.len() {
            let prev = pts[i - 1].1;
            if up {
                pts[i].1.x = unwrap(pts[i].1.x, prev.x, TAU);
            }
            if vp {
                pts[i].1.y = unwrap(pts[i].1.y, prev.y, TAU);
            }
        }
        // At a pole or apex the angle is undefined: take it from the nearest regular
        // sample of the same edge.
        if let Some(first_regular) = pts.iter().position(|s| !s.2) {
            let mut last_u = pts[first_regular].1.x;
            for i in 0..pts.len() {
                if pts[i].2 {
                    pts[i].1.x = if i < first_regular {
                        pts[first_regular].1.x
                    } else {
                        last_u
                    };
                } else {
                    last_u = pts[i].1.x;
                }
            }
            // Re-unwrap the regular samples after a pole so the edge stays continuous.
            for i in 1..pts.len() {
                let prev = pts[i - 1].1;
                if up {
                    pts[i].1.x = unwrap(pts[i].1.x, prev.x, TAU);
                }
            }
        }
        if !fw {
            pts.reverse();
        }
        out.push(pts);
    }
    out
}

/// Join a loop's coedge samples into one unwrapped closed polygon: consecutive coedges
/// meet at the same parameters except where they meet at a pole or apex, where the jump
/// in `u` is free. Free jumps are chosen so the loop closes and winds the way
/// `want_positive` says (`None`: either way). Returns the per-coedge shifts applied, or
/// `None` if no choice closes the loop (it winds around the surface).
pub(crate) fn join_loop(
    surface: &FaceSurface,
    segs: &mut [Samples],
    want_positive: Option<bool>,
) -> Option<()> {
    let (up, vp) = periodicity(surface);
    let n = segs.len();
    // Continuity shift of each coedge relative to its predecessor, and which joints are
    // free (singular).
    let mut base = vec![(0.0, 0.0); n];
    let mut free = vec![false; n];
    for i in 1..n {
        let prev = segs[i - 1].last().map(|s| (s.1, s.2));
        let first = segs[i].first().map(|s| (s.1, s.2));
        let (Some((pu, ps)), Some((fu, fs))) = (prev, first) else {
            continue;
        };
        free[i] = up && (ps || fs);
        base[i] = (
            if up {
                unwrap(fu.x, pu.x, TAU) - fu.x
            } else {
                0.0
            },
            if vp {
                unwrap(fu.y, pu.y, TAU) - fu.y
            } else {
                0.0
            },
        );
    }
    let free_idx: Vec<usize> = (1..n).filter(|&i| free[i]).collect();
    let choices: Vec<i32> = if free_idx.len() <= 4 {
        vec![0, -1, 1]
    } else {
        vec![0]
    };
    let combos = choices.len().pow(free_idx.len() as u32);
    let closing_free = up && segs[0].first().is_some_and(|s| s.2);
    let mut best: Option<Vec<(f64, f64)>> = None;
    for c in 0..combos {
        let mut k = c;
        let mut extra = vec![0.0; n];
        for &i in &free_idx {
            extra[i] = f64::from(choices[k % choices.len()]) * TAU;
            k /= choices.len();
        }
        // Cumulative shifts.
        let mut shift = vec![(0.0, 0.0); n];
        let mut acc = (0.0, 0.0);
        for i in 0..n {
            if i > 0 {
                // Shift relative to the predecessor after its own shift.
                let prev_end = segs[i - 1].last().map(|s| s.1).unwrap_or(Point2::origin());
                let first = segs[i].first().map(|s| s.1).unwrap_or(Point2::origin());
                let pu = prev_end.x + acc.0;
                let pv = prev_end.y + acc.1;
                let su = if up {
                    unwrap(first.x, pu, TAU) - first.x
                } else {
                    0.0
                };
                let sv = if vp {
                    unwrap(first.y, pv, TAU) - first.y
                } else {
                    0.0
                };
                acc = (su + extra[i], sv);
                let _ = base[i];
            }
            shift[i] = acc;
        }
        // Closure: the end of the last coedge must meet the start of the first.
        let end = segs[n - 1].last().map(|s| s.1).unwrap_or(Point2::origin());
        let start = segs[0].first().map(|s| s.1).unwrap_or(Point2::origin());
        let du = end.x + shift[n - 1].0 - start.x;
        let dv = end.y + shift[n - 1].1 - start.y;
        let closes_u = !up || closing_free || du.abs() < 1e-6;
        let closes_v = !vp || dv.abs() < 1e-6;
        if !(closes_u && closes_v) {
            continue;
        }
        let poly: Vec<Point2> = segs
            .iter()
            .zip(&shift)
            .flat_map(|(s, sh)| {
                s.iter()
                    .map(move |p| Point2::new(p.1.x + sh.0, p.1.y + sh.1))
            })
            .collect();
        let area = c360_topology::signed_area2(&poly);
        if area.abs() < 1e-12 {
            continue;
        }
        if want_positive.is_some_and(|w| w != (area > 0.0)) {
            continue;
        }
        best = Some(shift);
        break;
    }
    let shift = best?;
    for (s, sh) in segs.iter_mut().zip(shift) {
        for p in s.iter_mut() {
            p.1.x += sh.0;
            p.1.y += sh.1;
        }
    }
    Some(())
}

impl Importer<'_> {
    fn vertex(&mut self, v: VertexId) -> c360_topology::VertexId {
        if let Some(x) = self.vertices.get(&v) {
            return *x;
        }
        let x = self.s.add_vertex(self.b.vertices[v.index()]);
        self.vertices.insert(v, x);
        x
    }

    fn edge(&mut self, e: EdgeId) -> Result<c360_topology::EdgeId, StepError> {
        if let Some(x) = self.edges.get(&e) {
            return Ok(*x);
        }
        let edge = &self.b.edges[e.index()];
        let (curve, t0, t1) = edge_geometry(self.b, e)?;
        let (v0, v1) = (self.vertex(edge.start), self.vertex(edge.end));
        let x = self
            .s
            .add_edge(curve, t0, t1, v0, v1)
            .map_err(|e| StepError::Invalid(e.to_string()))?;
        self.edges.insert(e, x);
        Ok(x)
    }

    fn face(
        &mut self,
        shell: c360_topology::ShellId,
        f: FaceId,
        orient: bool,
    ) -> Result<(), StepError> {
        let face = &self.b.faces[f.index()];
        let surface = face_surface(self.b, face.surface)?;
        let same_sense = face.same_sense == orient;
        let mut loops: Vec<(Vec<(c360_topology::EdgeId, bool)>, bool)> = Vec::new();
        for bound in &face.bounds {
            let Loop::Edges(edges) = &bound.r#loop else {
                // Vertex loops (cone apexes, sphere poles) carry no boundary in parameter
                // space; the p-curves of the edges meeting there already reach the pole.
                continue;
            };
            let reverse = bound.orientation != orient;
            let mut lp = Vec::with_capacity(edges.len());
            for oe in edges {
                lp.push((self.edge(oe.edge)?, oe.forward != reverse));
            }
            if reverse {
                lp.reverse();
            }
            loops.push((lp, bound.outer));
        }
        if loops.is_empty() {
            return Err(StepError::Unsupported(
                "faces without edge boundaries on this surface".into(),
            ));
        }
        // Parameter-space polygons of every loop.
        let mut sampled: Vec<Vec<Samples>> = Vec::with_capacity(loops.len());
        let known_outer = loops.iter().position(|l| l.1);
        for (li, (lp, _)) in loops.iter().enumerate() {
            let curves: Vec<_> = lp
                .iter()
                .map(|&(e, _)| {
                    let edge = self.s.edge(e);
                    (
                        edge.curve.clone(),
                        edge.t_start,
                        edge.t_end,
                        self.s.vertex(edge.start).point,
                        self.s.vertex(edge.end).point,
                    )
                })
                .collect();
            let fw: Vec<bool> = lp.iter().map(|l| l.1).collect();
            let mut segs = sample_loop(&surface, &curves, &fw);
            // Loops through a pole or apex are outer loops in practice.
            let is_outer = known_outer.map_or(loops.len() == 1, |o| o == li);
            let want = (is_outer || loops.len() == 1).then_some(same_sense);
            if join_loop(&surface, &mut segs, want).is_none()
                && join_loop(&surface, &mut segs, None).is_none()
            {
                return Err(StepError::Unsupported(
                    "a face boundary that winds around its surface without a seam".into(),
                ));
            }
            sampled.push(segs);
        }
        // The outer loop: the flagged one, else the one winding the outer way with the
        // largest area.
        let outer = match known_outer {
            Some(i) => i,
            None => {
                let areas: Vec<f64> = sampled
                    .iter()
                    .map(|segs| {
                        let poly: Vec<Point2> = segs.iter().flatten().map(|s| s.1).collect();
                        c360_topology::signed_area2(&poly)
                    })
                    .collect();
                let sign = if same_sense { 1.0 } else { -1.0 };
                (0..areas.len())
                    .max_by(|&a, &b| (areas[a] * sign).total_cmp(&(areas[b] * sign)))
                    .unwrap_or(0)
            }
        };
        let mut order: Vec<usize> = (0..loops.len()).collect();
        order.retain(|&k| k != outer);
        order.insert(0, outer);
        let (up, vp) = periodicity(&surface);
        // Inner loops are shifted by whole periods to sit inside the outer loop.
        let (ou0, ou1, ov0, ov1) = bounds_of(&sampled[outer]);
        let mut specs: Vec<Vec<CoedgeSpec>> = Vec::with_capacity(loops.len());
        for &li in &order {
            let segs = &mut sampled[li];
            if li != outer {
                let (u0, u1, v0, v1) = bounds_of(segs);
                let su = if up {
                    period_shift((u0 + u1) / 2.0, (ou0 + ou1) / 2.0)
                } else {
                    0.0
                };
                let sv = if vp {
                    period_shift((v0 + v1) / 2.0, (ov0 + ov1) / 2.0)
                } else {
                    0.0
                };
                for s in segs.iter_mut().flatten() {
                    s.1.x += su;
                    s.1.y += sv;
                }
            }
            let mut lp_specs = Vec::with_capacity(segs.len());
            for (&(e, forward), pts) in loops[li].0.iter().zip(segs.iter()) {
                if surface.is_planar() {
                    lp_specs.push(CoedgeSpec::new(e, forward));
                    continue;
                }
                let mut by_t: Vec<(f64, Point2)> = pts.iter().map(|s| (s.0, s.1)).collect();
                if !forward {
                    by_t.reverse();
                }
                let (pc, err) = fit_pcurve(&surface, &self.s.edge(e).curve, &by_t)?;
                let edge = self.s.edge_mut(e);
                edge.tolerance = edge.tolerance.max(err * 1.5);
                lp_specs.push(CoedgeSpec::with_pcurve(e, forward, pc));
            }
            specs.push(lp_specs);
        }
        self.s
            .add_face(shell, surface, same_sense, &specs)
            .map_err(|e| StepError::Invalid(e.to_string()))?;
        Ok(())
    }
}

/// The multiple of `2π` that moves `center` nearest to `target`.
fn period_shift(center: f64, target: f64) -> f64 {
    ((target - center) / TAU).round() * TAU
}

fn bounds_of(samples: &[Samples]) -> (f64, f64, f64, f64) {
    let mut b = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for s in samples.iter().flatten() {
        b.0 = b.0.min(s.1.x);
        b.1 = b.1.max(s.1.x);
        b.2 = b.2.min(s.1.y);
        b.3 = b.3.max(s.1.y);
    }
    b
}

/// Whether `p` is where the surface's angular parameter is undefined (a pole or apex).
pub(crate) fn is_singular(surface: &FaceSurface, p: &Point3) -> bool {
    let l = surface.frame().to_local(p);
    let rho = l.x.hypot(l.y);
    match surface {
        FaceSurface::Sphere(s) => rho <= 1e-9 * s.radius.max(1.0),
        FaceSurface::Cone(_) => rho <= 1e-9 * (1.0 + l.z.abs()),
        _ => false,
    }
}

/// Samples along an edge for its p-curve: enough that consecutive samples on a periodic
/// surface are less than half a period apart, and that a spline through them follows the
/// true p-curve closely.
fn pcurve_samples(curve: &EdgeCurve, t0: f64, t1: f64) -> usize {
    let opts = SamplingTolerance::new(1e-3, PI / 32.0);
    let n = curve.sample_params(t0, t1, &opts).len() - 1;
    match curve {
        EdgeCurve::Line(_) => 16,
        _ => n.clamp(16, 512),
    }
}

/// An affine p-curve when the samples lie on one, else an interpolating cubic spline,
/// refined until it maps onto the edge to within 1e-7 of the model size. `samples` are
/// `(edge parameter, uv)` with increasing parameters. Also returns the largest distance
/// between the edge and the surface image of its p-curve.
fn fit_pcurve(
    surface: &FaceSurface,
    curve: &EdgeCurve,
    samples: &[(f64, Point2)],
) -> Result<(PCurve, f64), StepError> {
    let (ta, a) = samples[0];
    let (tb, b) = samples[samples.len() - 1];
    let dir: Vector2 = (b - a) / (tb - ta);
    let scale = 1.0 + a.coords.norm().max(b.coords.norm());
    let mismatch = |pc: &PCurve, ts: &mut dyn Iterator<Item = f64>| {
        ts.map(|t| (surface.point_at(pc.uv_at(t)) - curve.point_at(t)).norm())
            .fold(0.0, f64::max)
    };
    let mids = |s: &[(f64, Point2)]| -> Vec<f64> {
        s.windows(2)
            .map(|w| (w[0].0 + w[1].0) / 2.0)
            .chain(s.iter().map(|p| p.0))
            .collect()
    };
    let affine = samples
        .iter()
        .all(|(t, uv)| (a + dir * (t - ta) - uv).norm() <= 1e-9 * scale);
    if affine {
        let pc = PCurve::new(a - dir * ta, dir);
        let err = mismatch(&pc, &mut mids(samples).into_iter());
        return Ok((pc, err));
    }
    let size = curve.bounding_box(ta, tb).diagonal().max(1e-3);
    let tol = 1e-7 * size;
    let mut samples = samples.to_vec();
    loop {
        let pts: Vec<_> = samples.iter().map(|s| s.1.coords).collect();
        let ts: Vec<f64> = samples.iter().map(|s| s.0).collect();
        let c = NurbsCurve2::interpolate(&pts, 3, Some(&ts))
            .map_err(|e| StepError::Invalid(format!("p-curve: {e}")))?;
        let pc = PCurve::Spline(Arc::new(c));
        let err = mismatch(&pc, &mut mids(&samples).into_iter());
        if err <= tol || samples.len() > 4096 {
            return Ok((pc, err));
        }
        // Halve every interval: the new samples are projections of the edge's midpoints,
        // unwrapped next to their neighbours.
        let mut finer = Vec::with_capacity(samples.len() * 2);
        for w in samples.windows(2) {
            finer.push(w[0]);
            let t = (w[0].0 + w[1].0) / 2.0;
            let p = curve.point_at(t);
            let mut uv = surface.param_of(&p);
            let (up, vp) = periodicity(surface);
            if is_singular(surface, &p) {
                uv.x = w[0].1.x;
            }
            if up {
                uv.x = unwrap(uv.x, w[0].1.x, TAU);
            }
            if vp {
                uv.y = unwrap(uv.y, w[0].1.y, TAU);
            }
            finer.push((t, uv));
        }
        finer.push(*samples.last().unwrap_or(&samples[0]));
        samples = finer;
    }
}

/// The parameter range of a periodic curve from angle `a0` to `a1`, counter-clockwise; a
/// full turn when the edge is closed.
fn periodic_range(a0: f64, a1: f64, closed: bool) -> (f64, f64) {
    if closed {
        return (a0, a0 + TAU);
    }
    let mut d = (a1 - a0).rem_euclid(TAU);
    if d < 1e-12 {
        d = TAU;
    }
    (a0, a0 + d)
}

/// A geometry NURBS curve from exchange data.
fn nurbs_curve(bs: &BSplineCurve) -> Result<NurbsCurve3, StepError> {
    let knots: Vec<f64> = bs
        .knots
        .iter()
        .zip(&bs.multiplicities)
        .flat_map(|(k, m)| std::iter::repeat_n(*k, *m as usize))
        .collect();
    let kv = KnotVector::new(bs.degree as usize, knots).map_err(|e| match e {
        c360_geometry::GeometryError::InvalidInput(m) if m.contains("clamped") => {
            StepError::Unsupported("unclamped (periodic) B-spline curves".into())
        }
        e => StepError::Invalid(e.to_string()),
    })?;
    let pts: Vec<Vector3> = bs.control_points.iter().map(|p| p.coords).collect();
    let weights = if bs.weights.is_empty() {
        vec![1.0; pts.len()]
    } else {
        bs.weights.clone()
    };
    NurbsCurve3::new(kv, pts, weights).map_err(|e| StepError::Invalid(e.to_string()))
}

pub(crate) trait FlipKeepX {
    fn flipped_keep_x(&self) -> Self;
}

impl FlipKeepX for Frame3 {
    /// The frame with `z` (and so `y`) reversed and `x` kept: a circle in it runs the
    /// other way from the same start angle.
    fn flipped_keep_x(&self) -> Self {
        Frame3 {
            origin: self.origin,
            x: self.x,
            y: -self.y,
            z: -self.z,
        }
    }
}
