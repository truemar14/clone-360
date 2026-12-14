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
use c360_geometry::{
    Circle3, Curve3, Ellipse3, KnotVector, NurbsCurve2, NurbsCurve3, NurbsSurface,
};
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
    let solids = add_bodies(&mut out, bodies)?;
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

/// A part or sub-assembly to export: its own bodies, in its own coordinates.
#[derive(Debug, Clone)]
pub struct ProductRef<'a> {
    /// Part number (written as the product id; the name is used when empty).
    pub id: &'a str,
    /// Display name.
    pub name: &'a str,
    /// Bodies of the product itself.
    pub bodies: Vec<BodyRef<'a>>,
}

/// A placed copy of `child` inside `parent` (indices into the products).
#[derive(Debug, Clone, PartialEq)]
pub struct OccurrenceRef {
    /// The containing product.
    pub parent: usize,
    /// The product placed.
    pub child: usize,
    /// Child coordinates to parent coordinates.
    pub placement: c360_core_math::Rigid3,
    /// Instance name.
    pub name: String,
}

/// An assembly: products with their own bodies, placed in each other by `occurrences`.
pub fn exchange_from_assembly(
    products: &[ProductRef<'_>],
    occurrences: &[OccurrenceRef],
) -> Result<BrepExchange, StepError> {
    let mut out = BrepExchange::default();
    let mut any = false;
    for p in products {
        let solids = add_bodies(&mut out, &p.bodies)?;
        any |= !solids.is_empty();
        out.add_product(Product {
            id: p.id.to_string(),
            name: p.name.to_string(),
            description: String::new(),
            solids,
        });
    }
    if !any {
        return Err(StepError::Invalid("nothing to write: no bodies".into()));
    }
    for o in occurrences {
        if o.parent >= products.len() || o.child >= products.len() || o.parent == o.child {
            return Err(StepError::Invalid(format!(
                "occurrence {} places product {} in {}",
                o.name, o.child, o.parent
            )));
        }
        out.occurrences.push(Occurrence {
            parent: ProductId(o.parent as u32),
            child: ProductId(o.child as u32),
            placement: o.placement,
            name: o.name.clone(),
        });
    }
    Ok(out)
}

/// Convert bodies into `out` (one solid per lump); returns the new solids.
fn add_bodies(out: &mut BrepExchange, bodies: &[BodyRef<'_>]) -> Result<Vec<SolidId>, StepError> {
    let mut solids = Vec::new();
    for body in bodies {
        let lumps = body.solid.lump_count();
        for (k, (_, lump)) in body.solid.lumps().enumerate() {
            let name = if lumps > 1 {
                format!("{} ({})", body.name, k + 1)
            } else {
                body.name.to_string()
            };
            let mut ex = Exporter::new(body.solid, out);
            let mut shells = Vec::new();
            let mut all_closed = true;
            for &sh in &lump.shells {
                let closed = shell_is_closed(body.solid, sh);
                all_closed &= closed;
                shells.push(ex.shell(sh, closed)?);
            }
            let Some((&outer, voids)) = shells.split_first() else {
                continue;
            };
            // Only closed shells bound a volume; surface bodies and open shells are written
            // as a shell-based surface model.
            let kind = if all_closed {
                SolidKind::Manifold {
                    outer,
                    voids: voids.to_vec(),
                }
            } else {
                SolidKind::Surfaces { shells }
            };
            solids.push(out.add_solid(Solid {
                name,
                kind,
                color: body.color,
            }));
        }
    }
    Ok(solids)
}

/// Whether every edge of the shell is used exactly twice by the shell's own faces.
fn shell_is_closed(s: &TopoSolid, sh: c360_topology::ShellId) -> bool {
    let mut uses: HashMap<c360_topology::EdgeId, usize> = HashMap::new();
    let faces = &s.shell(sh).faces;
    if faces.is_empty() {
        return false;
    }
    for &f in faces {
        for &l in &s.face(f).loops {
            for c in s.loop_coedges(l) {
                *uses.entry(s.coedge(c).edge).or_default() += 1;
            }
        }
    }
    uses.values().all(|&n| n == 2)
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

    fn shell(&mut self, sh: c360_topology::ShellId, closed: bool) -> Result<ShellId, StepError> {
        let mut faces = Vec::new();
        for &f in &self.s.shell(sh).faces {
            faces.push((self.face(f)?, true));
        }
        Ok(self.out.add_shell(Shell { faces, closed }))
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
            FaceSurface::Nurbs(n) => Surface::BSpline(bspline_surface_of(n)),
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

/// One product of an assembly read for import: its own bodies, in its own coordinates.
#[derive(Debug, Clone, Default)]
pub struct ImportedPart {
    /// The product's name.
    pub name: String,
    /// Bodies that converted, in the product's coordinates.
    pub bodies: Vec<ImportedBody>,
}

/// One placement of a product inside another.
#[derive(Debug, Clone)]
pub struct ImportedOccurrence {
    /// Index of the containing product in [`AssemblyImport::parts`].
    pub parent: usize,
    /// Index of the placed product.
    pub child: usize,
    /// Maps child coordinates into parent coordinates.
    pub placement: Rigid3,
    /// Instance name from the file.
    pub name: String,
}

/// A STEP file's product structure with each product's bodies converted once, for
/// importing it as components (each product a component, each placement an occurrence).
#[derive(Debug, Clone, Default)]
pub struct AssemblyImport {
    /// Products, indexed like the file's.
    pub parts: Vec<ImportedPart>,
    /// Placements of products in products.
    pub occurrences: Vec<ImportedOccurrence>,
    /// Products nothing places (the top-level assemblies or parts).
    pub roots: Vec<usize>,
    /// Bodies that could not be converted, and why.
    pub warnings: Vec<String>,
}

impl AssemblyImport {
    /// Whether the file is an assembly (some product places another).
    pub fn is_assembly(&self) -> bool {
        !self.occurrences.is_empty()
    }
}

/// Read the product structure of `b`, converting each product's bodies once. Files
/// without products give one unnamed part holding every solid.
pub fn assembly_from_exchange(b: &BrepExchange) -> AssemblyImport {
    let mut out = AssemblyImport::default();
    let convert = |sid: SolidId, product_name: &str, out: &mut AssemblyImport| {
        let solid = &b.solids[sid.index()];
        let base = if !solid.name.is_empty() {
            solid.name.clone()
        } else if !product_name.is_empty() {
            product_name.to_string()
        } else {
            "Body".into()
        };
        match solid_from_exchange(b, sid) {
            Ok(topo) => Some(ImportedBody {
                name: base,
                solid: topo,
                color: solid.color.or_else(|| first_face_color(b, solid)),
            }),
            Err(e) => {
                out.warnings.push(format!("{base} was not imported: {e}"));
                None
            }
        }
    };
    if b.products.is_empty() {
        let mut part = ImportedPart::default();
        for i in 0..b.solids.len() {
            if let Some(body) = convert(SolidId(i as u32), "", &mut out) {
                part.bodies.push(body);
            }
        }
        out.parts.push(part);
        out.roots.push(0);
        return out;
    }
    for product in &b.products {
        let mut part = ImportedPart {
            name: product.name.clone(),
            bodies: Vec::new(),
        };
        for s in &product.solids {
            if let Some(body) = convert(*s, &product.name, &mut out) {
                part.bodies.push(body);
            }
        }
        out.parts.push(part);
    }
    out.occurrences = b
        .occurrences
        .iter()
        .map(|o| ImportedOccurrence {
            parent: o.parent.index(),
            child: o.child.index(),
            placement: o.placement,
            name: o.name.clone(),
        })
        .collect();
    out.roots = b.root_products().iter().map(|p| p.index()).collect();
    out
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
            let tol = 1e-6 * (1.0 + p0.coords.norm());
            let curve_closed =
                (Point3::from(c.point(dom.min)) - Point3::from(c.point(dom.max))).norm() <= tol;
            let mut t0 = c.closest_point(&p0, dom).t;
            let at_end = |t: f64| {
                (t - dom.min).abs() < 1e-9 * (1.0 + dom.length())
                    || (t - dom.max).abs() < 1e-9 * (1.0 + dom.length())
            };
            let mut t1 = if closed {
                t0
            } else {
                c.closest_point(&p1, dom).t
            };
            // On a closed curve an edge may start anywhere and run across the curve's
            // own start: begin the curve at the edge's start instead.
            if curve_closed && !at_end(t0) && (closed || t1 <= t0) {
                c = rotate_closed(&c, t0)?;
                let dom = c.param_range();
                t0 = dom.min;
                t1 = if closed {
                    dom.max
                } else {
                    c.closest_point(&p1, dom).t
                };
            } else if closed {
                let start = Point3::from(c.point(dom.min));
                if (start - p0).norm() > 1e-4 * (1.0 + p0.coords.norm()) {
                    return Err(StepError::Unsupported(
                        "closed B-spline edges whose vertex is not at the curve's end".into(),
                    ));
                }
                (t0, t1) = (dom.min, dom.max);
            } else if curve_closed && t1 <= t0 && at_end(t1) {
                // The edge ends where the closed curve ends.
                t1 = dom.max;
            }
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

/// The kernel surface of a face, and whether its natural normal is opposite to the STEP
/// surface's (so the face's sense must be flipped).
pub(crate) fn face_surface(
    b: &BrepExchange,
    face: &Face,
) -> Result<(FaceSurface, bool), StepError> {
    Ok(match &b.surfaces[face.surface.index()] {
        Surface::Plane { frame } => (
            FaceSurface::Plane(Plane {
                frame: frame3(frame)?,
            }),
            false,
        ),
        Surface::Cylinder { frame, radius } => (
            FaceSurface::Cylinder(Cylinder {
                frame: frame3(frame)?,
                radius: *radius,
            }),
            false,
        ),
        Surface::Cone {
            frame,
            radius,
            semi_angle,
        } => (
            FaceSurface::Cone(Cone {
                frame: frame3(frame)?,
                radius: *radius,
                half_angle: *semi_angle,
            }),
            false,
        ),
        Surface::Sphere { frame, radius } => (
            FaceSurface::Sphere(Sphere {
                frame: frame3(frame)?,
                radius: *radius,
            }),
            false,
        ),
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
        } => (
            FaceSurface::Torus(Torus {
                frame: frame3(frame)?,
                major_radius: *major_radius,
                minor_radius: *minor_radius,
            }),
            false,
        ),
        Surface::BSpline(bs) => {
            let n = nurbs_surface(bs)?;
            // Keep poles (collapsed boundaries) on the v sides, where `u` is the
            // undefined parameter, as on spheres and cones.
            if has_pole(&n, true) && !has_pole(&n, false) {
                (FaceSurface::nurbs(n.transposed()), true)
            } else {
                (FaceSurface::nurbs(n), false)
            }
        }
        Surface::LinearExtrusion { curve, direction } => {
            extrusion_surface(b, face, &b.curves[curve.index()], *direction)?
        }
        Surface::Revolution {
            curve,
            axis_origin,
            axis_direction,
        } => revolution_surface(
            b,
            face,
            &b.curves[curve.index()],
            *axis_origin,
            *axis_direction,
        )?,
        Surface::Unsupported { type_name } => {
            return Err(StepError::Unsupported(type_name.clone()));
        }
    })
}

/// Points spread over a face's boundary: every edge sampled at 17 points.
fn boundary_points(b: &BrepExchange, face: &Face) -> Vec<Point3> {
    let mut out = Vec::new();
    for bound in &face.bounds {
        match &bound.r#loop {
            Loop::Vertex(v) => out.push(b.vertices[v.index()]),
            Loop::Edges(edges) => {
                for oe in edges {
                    let e = &b.edges[oe.edge.index()];
                    out.push(b.vertices[e.start.index()]);
                    out.push(b.vertices[e.end.index()]);
                    if let Ok((c, t0, t1)) = edge_geometry(b, oe.edge) {
                        out.extend((1..16).map(|i| c.point_at(t0 + (t1 - t0) * i as f64 / 16.0)));
                    }
                }
            }
        }
    }
    out
}

/// A finite NURBS curve for an extrusion or revolution profile. Lines have no ends of
/// their own, so `range` gives the parameter range to cover.
fn profile_nurbs(curve: &Curve, range: Option<(f64, f64)>) -> Result<NurbsCurve3, StepError> {
    let err = |e: c360_geometry::GeometryError| StepError::Invalid(e.to_string());
    match curve {
        Curve::Line { origin, direction } => {
            let (t0, t1) =
                range.ok_or_else(|| StepError::Invalid("unbounded line profile".into()))?;
            Ok(NurbsCurve3::line(
                origin + direction * t0,
                origin + direction * t1,
            ))
        }
        Curve::Circle { frame, radius } => NurbsCurve3::circular_arc(
            &Circle3 {
                frame: frame3(frame)?,
                radius: *radius,
            },
            Interval::new(0.0, TAU),
        )
        .map_err(err),
        Curve::Ellipse {
            frame,
            semi_axis_1,
            semi_axis_2,
        } => {
            let e = Ellipse3::new(frame3(frame)?, *semi_axis_1, *semi_axis_2).map_err(err)?;
            NurbsCurve3::elliptical_arc(&e, Interval::new(0.0, TAU)).map_err(err)
        }
        Curve::BSpline(bs) => nurbs_curve(bs),
        Curve::Unsupported { type_name } => Err(StepError::Unsupported(format!(
            "surfaces swept from {type_name} curves"
        ))),
    }
}

/// `SURFACE_OF_LINEAR_EXTRUSION`: a plane or cylinder when the profile is a line or a
/// circle swept along its axis, otherwise a NURBS extrusion long enough for the face.
fn extrusion_surface(
    b: &BrepExchange,
    face: &Face,
    curve: &Curve,
    d: Vector3,
) -> Result<(FaceSurface, bool), StepError> {
    let d = d
        .try_normalize(1e-300)
        .ok_or_else(|| StepError::Invalid("zero extrusion direction".into()))?;
    match curve {
        Curve::Line { origin, direction } => {
            // STEP's normal is C'(u) × V.
            let n = direction.cross(&d);
            let frame = Frame3::new(*origin, n, *direction)
                .ok_or_else(|| StepError::Invalid("extrusion of a line along itself".into()))?;
            return Ok((FaceSurface::Plane(Plane { frame }), false));
        }
        Curve::Circle { frame, radius } if frame.z.normalize().cross(&d).norm() < 1e-9 => {
            // C'(u) × V points away from the axis when V is along the circle's normal.
            let flip = frame.z.dot(&d) < 0.0;
            return Ok((
                FaceSurface::Cylinder(Cylinder {
                    frame: frame3(frame)?,
                    radius: *radius,
                }),
                flip,
            ));
        }
        _ => {}
    }
    let profile = profile_nurbs(curve, None)?;
    let heights: Vec<f64> = profile.control_points().iter().map(|p| p.dot(&d)).collect();
    let (c0, c1) = min_max(heights.iter().copied());
    let (p0, p1) = min_max(boundary_points(b, face).iter().map(|p| p.coords.dot(&d)));
    // Exactly the heights the face spans when the profile lies across the direction
    // (the usual case), so the surface ends where the face does.
    let (v0, v1) = (p0 - c1, p1 - c0);
    if v1 - v0 <= 1e-9 {
        return Err(StepError::Invalid(
            "a face of zero height on an extrusion".into(),
        ));
    }
    let base = profile.map_points(|p| p + d * v0);
    Ok((
        FaceSurface::nurbs(NurbsSurface::extrusion(&base, d * (v1 - v0))),
        false,
    ))
}

/// `SURFACE_OF_REVOLUTION`: a cylinder, cone, plane, sphere or torus when the profile is
/// a line or a circle in a plane through the axis, otherwise a NURBS surface of
/// revolution with `u` the angle (as in STEP) and `v` along the profile.
fn revolution_surface(
    b: &BrepExchange,
    face: &Face,
    curve: &Curve,
    axis_origin: Point3,
    axis: Vector3,
) -> Result<(FaceSurface, bool), StepError> {
    let a = axis
        .try_normalize(1e-300)
        .ok_or_else(|| StepError::Invalid("zero revolution axis".into()))?;
    let radial = |p: &Point3| -> Vector3 {
        let r = p - axis_origin;
        r - a * r.dot(&a)
    };
    let analytic = match curve {
        Curve::Line { origin, direction } => {
            let d = direction.normalize();
            let r0 = radial(origin);
            let coplanar = (origin - axis_origin).dot(&a.cross(&d)).abs()
                <= 1e-9 * (1.0 + (origin - axis_origin).norm());
            if d.cross(&a).norm() < 1e-9 {
                let rho = r0.norm();
                (rho > 1e-12)
                    .then(|| Frame3::new(axis_origin, a, r0))
                    .flatten()
                    .map(|frame| FaceSurface::Cylinder(Cylinder { frame, radius: rho }))
            } else if !coplanar {
                None
            } else if d.dot(&a).abs() < 1e-9 {
                let centre = axis_origin + a * (origin - axis_origin).dot(&a);
                Frame3::from_normal(centre, a).map(|frame| FaceSurface::Plane(Plane { frame }))
            } else {
                // A cone: its radius grows along +z by the half-angle.
                let probe = if r0.norm() > 1e-9 {
                    *origin
                } else {
                    origin + d
                };
                let rho_dir = radial(&probe).normalize();
                let (dh, dr) = (d.dot(&a), d.dot(&rho_dir));
                let z = if dr / dh >= 0.0 { a } else { -a };
                let centre = axis_origin + a * (origin - axis_origin).dot(&a);
                Frame3::new(centre, z, rho_dir).map(|frame| {
                    FaceSurface::Cone(Cone {
                        frame,
                        radius: r0.norm(),
                        half_angle: (dr / dh).abs().atan(),
                    })
                })
            }
        }
        Curve::Circle { frame, radius } => {
            let n = frame.z.normalize();
            let in_plane = n.dot(&a).abs() < 1e-9
                && (frame.origin - axis_origin).dot(&n).abs()
                    <= 1e-9 * (1.0 + (frame.origin - axis_origin).norm());
            let rc = radial(&frame.origin);
            let centre = axis_origin + a * (frame.origin - axis_origin).dot(&a);
            if !in_plane {
                None
            } else if rc.norm() <= 1e-9 * (1.0 + radius) {
                Frame3::from_normal(frame.origin, a).map(|f| {
                    FaceSurface::Sphere(Sphere {
                        frame: f,
                        radius: *radius,
                    })
                })
            } else {
                Frame3::new(centre, a, rc).map(|f| {
                    FaceSurface::Torus(Torus {
                        frame: f,
                        major_radius: rc.norm(),
                        minor_radius: *radius,
                    })
                })
            }
        }
        _ => None,
    };
    // STEP's normal at angle 0 and profile parameter t is (a × (C − O)) × C'(t).
    let step_normal = |p: Point3, tangent: Vector3| a.cross(&(p - axis_origin)).cross(&tangent);
    if let Some(surface) = analytic {
        let profile = profile_nurbs(curve, Some((0.0, 1.0)))?;
        let dom = profile.param_range();
        // A profile point off the axis, to compare normals at.
        let (p, t) = (1..8)
            .map(|i| {
                let t = dom.min + (dom.max - dom.min) * i as f64 / 8.0;
                (Point3::from(profile.point(t)), profile.derivatives(t, 1)[1])
            })
            .find(|(p, _)| radial(p).norm() > 1e-9)
            .ok_or_else(|| StepError::Invalid("revolved profile lies on its axis".into()))?;
        let ours = surface.normal_at(surface.param_of(&p));
        return Ok((surface, ours.dot(&step_normal(p, t)) < 0.0));
    }
    let range = if let Curve::Line { origin, direction } = curve {
        // A skew line sweeps a hyperboloid: cover the face's heights along the axis.
        let dh = direction.dot(&a);
        let (h0, h1) = min_max(
            boundary_points(b, face)
                .iter()
                .map(|p| (p - origin).dot(&a) / dh),
        );
        let pad = 0.01 * (h1 - h0).abs().max(1e-3);
        Some((h0.min(h1) - pad, h0.max(h1) + pad))
    } else {
        None
    };
    let profile = profile_nurbs(curve, range)?;
    let n = NurbsSurface::revolution(&profile, axis_origin, a, TAU)
        .map_err(|e| StepError::Invalid(e.to_string()))?;
    // Ours has u along the profile and v the angle; STEP's the other way round.
    Ok((FaceSurface::nurbs(n.transposed()), false))
}

fn min_max(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    })
}

/// A geometry NURBS surface from exchange data (clamping unclamped knot vectors).
fn nurbs_surface(bs: &BSplineSurface) -> Result<NurbsSurface, StepError> {
    let (pu, pv) = (bs.u_degree as usize, bs.v_degree as usize);
    let nu = bs.control_points.len();
    let nv = bs.control_points.first().map_or(0, Vec::len);
    if bs.control_points.iter().any(|r| r.len() != nv) {
        return Err(StepError::Invalid(
            "a B-spline surface with ragged control rows".into(),
        ));
    }
    let mut ku = full_knots(&bs.u_knots, &bs.u_multiplicities);
    let mut kv = full_knots(&bs.v_knots, &bs.v_multiplicities);
    check_counts(&ku, nu, pu)?;
    check_counts(&kv, nv, pv)?;
    let weight = |i: usize, j: usize| {
        bs.weights
            .get(i)
            .and_then(|r| r.get(j))
            .copied()
            .unwrap_or(1.0)
    };
    // Rows along u, each the homogeneous points of one row of the net.
    let mut rows: Vec<Vec<f64>> = (0..nu)
        .map(|i| {
            (0..nv)
                .flat_map(|j| {
                    let (p, w) = (bs.control_points[i][j], weight(i, j));
                    [p.x * w, p.y * w, p.z * w, w]
                })
                .collect()
        })
        .collect();
    crate::clamp::clamp(&mut ku, &mut rows, pu);
    let nu = rows.len();
    // Then along v: columns of the clamped net.
    let mut cols: Vec<Vec<f64>> = (0..nv)
        .map(|j| {
            (0..nu)
                .flat_map(|i| rows[i][4 * j..4 * j + 4].to_vec())
                .collect()
        })
        .collect();
    crate::clamp::clamp(&mut kv, &mut cols, pv);
    let nv = cols.len();
    let mut points = Vec::with_capacity(nu * nv);
    let mut weights = Vec::with_capacity(nu * nv);
    for i in 0..nu {
        for col in &cols {
            let h = &col[4 * i..4 * i + 4];
            points.push(Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]));
            weights.push(h[3]);
        }
    }
    let ku = KnotVector::new(pu, ku).map_err(|e| StepError::Invalid(e.to_string()))?;
    let kv = KnotVector::new(pv, kv).map_err(|e| StepError::Invalid(e.to_string()))?;
    NurbsSurface::new(ku, kv, points, weights).map_err(|e| StepError::Invalid(e.to_string()))
}

/// Exchange data for a NURBS surface.
fn bspline_surface_of(n: &NurbsSurface) -> BSplineSurface {
    let (nu, nv) = n.counts();
    let pts = n.control_points();
    let w = n.weights();
    let rational = w.iter().any(|&x| (x - 1.0).abs() > 1e-15);
    let split = |k: &KnotVector| -> (Vec<f64>, Vec<u32>) {
        k.distinct().into_iter().map(|(v, m)| (v, m as u32)).unzip()
    };
    let (u_knots, u_multiplicities) = split(n.knots_u());
    let (v_knots, v_multiplicities) = split(n.knots_v());
    BSplineSurface {
        u_degree: n.knots_u().degree() as u32,
        v_degree: n.knots_v().degree() as u32,
        control_points: (0..nu)
            .map(|i| pts[i * nv..(i + 1) * nv].to_vec())
            .collect(),
        weights: if rational {
            (0..nu).map(|i| w[i * nv..(i + 1) * nv].to_vec()).collect()
        } else {
            Vec::new()
        },
        u_knots,
        u_multiplicities,
        v_knots,
        v_multiplicities,
        u_closed: nurbs_closed(n, true),
        v_closed: nurbs_closed(n, false),
    }
}

/// The size of a NURBS surface's control net (for tolerances).
fn net_size(n: &NurbsSurface) -> f64 {
    let (lo, hi) = n.control_points().iter().fold(
        (
            Vector3::repeat(f64::INFINITY),
            Vector3::repeat(f64::NEG_INFINITY),
        ),
        |(lo, hi), p| (lo.inf(&p.coords), hi.sup(&p.coords)),
    );
    (hi - lo).norm().max(1e-9)
}

/// Control points of one boundary of the net: a `u` side (`i = 0` or last, all `j`)
/// when `u_side`, else a `v` side.
fn boundary_rows(n: &NurbsSurface, u_side: bool) -> [Vec<Point3>; 2] {
    let (nu, nv) = n.counts();
    let p = n.control_points();
    if u_side {
        [p[..nv].to_vec(), p[(nu - 1) * nv..].to_vec()]
    } else {
        [
            (0..nu).map(|i| p[i * nv]).collect(),
            (0..nu).map(|i| p[i * nv + nv - 1]).collect(),
        ]
    }
}

/// Whether a `u` side (or a `v` side) of the surface collapses to a point.
fn has_pole(n: &NurbsSurface, u_side: bool) -> bool {
    let tol = 1e-9 * net_size(n);
    boundary_rows(n, u_side)
        .iter()
        .any(|row| row.iter().all(|q| (q - row[0]).norm() <= tol))
}

/// The points where a `v` side of the surface collapses (where `u` is undefined).
fn nurbs_poles(n: &NurbsSurface) -> Vec<Point3> {
    let tol = 1e-9 * net_size(n);
    boundary_rows(n, false)
        .into_iter()
        .filter(|row| row.iter().all(|q| (q - row[0]).norm() <= tol))
        .map(|row| row[0])
        .collect()
}

/// Whether the surface closes on itself in `u` (or `v`): its two opposite boundaries
/// coincide.
fn nurbs_closed(n: &NurbsSurface, u_side: bool) -> bool {
    let tol = 1e-7 * net_size(n);
    let [a, b] = boundary_rows(n, u_side);
    a.iter().zip(&b).all(|(p, q)| (p - q).norm() <= tol)
}

/// The period of `u` (and `v`) of a surface, for parameters that wrap around: angles on
/// analytic surfaces, the whole domain of a NURBS surface that closes on itself.
pub(crate) fn periodicity(surface: &FaceSurface) -> (Option<f64>, Option<f64>) {
    match surface {
        FaceSurface::Plane(_) => (None, None),
        FaceSurface::Cylinder(_) | FaceSurface::Cone(_) | FaceSurface::Sphere(_) => {
            (Some(TAU), None)
        }
        FaceSurface::Torus(_) => (Some(TAU), Some(TAU)),
        FaceSurface::Nurbs(n) => {
            let period =
                |u_side: bool, k: &KnotVector| nurbs_closed(n, u_side).then(|| k.domain().length());
            (period(true, n.knots_u()), period(false, n.knots_v()))
        }
    }
}

/// One coedge's samples in loop order: `(edge parameter, uv, at a pole or apex)`.
type Samples = Vec<(f64, Point2, bool)>;

/// Sample the coedges of a loop on `surface` in loop order, each unwrapped continuously
/// along itself, with poles and apexes given the angle of their nearest regular sample.
pub(crate) fn sample_loop(
    surf: &Surf,
    curves: &[(EdgeCurve, f64, f64, Point3, Point3)],
    forward: &[bool],
) -> Vec<Samples> {
    let surface = &surf.surface;
    let (up, vp) = surf.periods;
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
                (t, surface.param_of(&p), surf.is_singular(&p))
            })
            .collect();
        // Continuity along the edge.
        for i in 1..pts.len() {
            let prev = pts[i - 1].1;
            if let Some(p) = up {
                pts[i].1.x = unwrap(pts[i].1.x, prev.x, p);
            }
            if let Some(p) = vp {
                pts[i].1.y = unwrap(pts[i].1.y, prev.y, p);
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
                if let Some(p) = up {
                    pts[i].1.x = unwrap(pts[i].1.x, prev.x, p);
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
    surf: &Surf,
    segs: &mut [Samples],
    want_positive: Option<bool>,
) -> Option<()> {
    let (up, vp) = surf.periods;
    let n = segs.len();
    // Joints at a pole or apex, where the jump in u is free.
    let mut free = vec![false; n];
    for i in 1..n {
        let ps = segs[i - 1].last().is_some_and(|s| s.2);
        let fs = segs[i].first().is_some_and(|s| s.2);
        free[i] = up.is_some() && (ps || fs);
    }
    let free_idx: Vec<usize> = (1..n).filter(|&i| free[i]).collect();
    let choices: Vec<i32> = if free_idx.len() <= 4 {
        vec![0, -1, 1]
    } else {
        vec![0]
    };
    let combos = choices.len().pow(free_idx.len() as u32);
    let closing_free = up.is_some() && segs[0].first().is_some_and(|s| s.2);
    let mut best: Option<Vec<(f64, f64)>> = None;
    for c in 0..combos {
        let mut k = c;
        let mut extra = vec![0.0; n];
        for &i in &free_idx {
            extra[i] = f64::from(choices[k % choices.len()]) * up.unwrap_or(0.0);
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
                let su = up.map_or(0.0, |p| unwrap(first.x, pu, p) - first.x);
                let sv = vp.map_or(0.0, |p| unwrap(first.y, pv, p) - first.y);
                acc = (su + extra[i], sv);
            }
            shift[i] = acc;
        }
        // Closure: the end of the last coedge must meet the start of the first.
        let end = segs[n - 1].last().map(|s| s.1).unwrap_or(Point2::origin());
        let start = segs[0].first().map(|s| s.1).unwrap_or(Point2::origin());
        let du = end.x + shift[n - 1].0 - start.x;
        let dv = end.y + shift[n - 1].1 - start.y;
        let closes_u = up.is_none() || closing_free || du.abs() < 1e-6;
        let closes_v = vp.is_none() || dv.abs() < 1e-6;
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
        // Files from other systems place vertices within their own tolerance of the
        // curve's ends; record that gap as the edge's tolerance.
        let gap = [(v0, t0), (v1, t1)]
            .iter()
            .map(|&(v, t)| (self.s.edge(x).curve.point_at(t) - self.s.vertex(v).point).norm())
            .fold(0.0, f64::max);
        if gap > 1e-9 {
            let edge = self.s.edge_mut(x);
            edge.tolerance = edge.tolerance.max(gap * 1.5);
        }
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
        let (surface, flip) = face_surface(self.b, face)?;
        let surf = Surf::new(surface.clone());
        let same_sense = (face.same_sense == orient) != flip;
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
            let mut segs = sample_loop(&surf, &curves, &fw);
            // Loops through a pole or apex are outer loops in practice.
            let is_outer = known_outer.map_or(loops.len() == 1, |o| o == li);
            let want = (is_outer || loops.len() == 1).then_some(same_sense);
            if join_loop(&surf, &mut segs, want).is_none()
                && join_loop(&surf, &mut segs, None).is_none()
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
        let (up, vp) = surf.periods;
        // A NURBS surface is only defined over its domain: move the outer loop there by
        // whole periods. Inner loops are then shifted to sit inside the outer loop.
        if let Some(n) = surface.as_nurbs() {
            let (u0, u1, v0, v1) = bounds_of(&sampled[outer]);
            let du = n.knots_u().domain();
            let dv = n.knots_v().domain();
            let su = up.map_or(0.0, |p| period_shift((u0 + u1) / 2.0, du.mid(), p));
            let sv = vp.map_or(0.0, |p| period_shift((v0 + v1) / 2.0, dv.mid(), p));
            for s in sampled[outer].iter_mut().flatten() {
                s.1.x += su;
                s.1.y += sv;
            }
        }
        let (ou0, ou1, ov0, ov1) = bounds_of(&sampled[outer]);
        let mut specs: Vec<Vec<CoedgeSpec>> = Vec::with_capacity(loops.len());
        for &li in &order {
            let segs = &mut sampled[li];
            if li != outer {
                let (u0, u1, v0, v1) = bounds_of(segs);
                let su = up.map_or(0.0, |p| period_shift((u0 + u1) / 2.0, (ou0 + ou1) / 2.0, p));
                let sv = vp.map_or(0.0, |p| period_shift((v0 + v1) / 2.0, (ov0 + ov1) / 2.0, p));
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
                let (pc, err) = fit_pcurve(&surf, &self.s.edge(e).curve, &by_t)?;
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

/// The multiple of `period` that moves `center` nearest to `target`.
fn period_shift(center: f64, target: f64, period: f64) -> f64 {
    ((target - center) / period).round() * period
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

/// A face surface with what p-curve computation asks about it again and again: its
/// periods and its poles.
pub(crate) struct Surf {
    pub(crate) surface: FaceSurface,
    pub(crate) periods: (Option<f64>, Option<f64>),
    poles: Vec<Point3>,
    pole_tol: f64,
}

impl Surf {
    pub(crate) fn new(surface: FaceSurface) -> Self {
        let periods = periodicity(&surface);
        let (poles, pole_tol) = match &surface {
            FaceSurface::Nurbs(n) => (nurbs_poles(n), 1e-7 * net_size(n)),
            _ => (Vec::new(), 0.0),
        };
        Self {
            surface,
            periods,
            poles,
            pole_tol,
        }
    }

    /// Whether `p` is where the surface's `u` is undefined (a pole or apex).
    pub(crate) fn is_singular(&self, p: &Point3) -> bool {
        let surface = &self.surface;
        if surface.as_nurbs().is_some() {
            return self.poles.iter().any(|q| (p - q).norm() <= self.pole_tol);
        }
        let l = surface.frame().to_local(p);
        let rho = l.x.hypot(l.y);
        match surface {
            FaceSurface::Sphere(s) => rho <= 1e-9 * s.radius.max(1.0),
            FaceSurface::Cone(_) => rho <= 1e-9 * (1.0 + l.z.abs()),
            _ => false,
        }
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
    surf: &Surf,
    curve: &EdgeCurve,
    samples: &[(f64, Point2)],
) -> Result<(PCurve, f64), StepError> {
    let surface = &surf.surface;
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
    // Edges from other systems often sit a little off their faces (within the sender's
    // tolerance): no p-curve gets closer than that gap, so it is part of the target.
    let gap = |s: &[(f64, Point2)]| {
        s.iter()
            .map(|(t, uv)| (surface.point_at(*uv) - curve.point_at(*t)).norm())
            .fold(0.0, f64::max)
    };
    let mut samples = samples.to_vec();
    let mut floor = gap(&samples);
    let mut previous = f64::INFINITY;
    loop {
        let pts: Vec<_> = samples.iter().map(|s| s.1.coords).collect();
        let ts: Vec<f64> = samples.iter().map(|s| s.0).collect();
        let c = NurbsCurve2::interpolate(&pts, 3, Some(&ts))
            .map_err(|e| StepError::Invalid(format!("p-curve: {e}")))?;
        let pc = PCurve::Spline(Arc::new(c));
        let err = mismatch(&pc, &mut mids(&samples).into_iter());
        // Done when within tolerance of the gap, or when halving no longer helps much.
        if err <= tol + floor * 1.05 || err > 0.6 * previous || samples.len() > 4096 {
            return Ok((pc, err));
        }
        previous = err;
        // Halve every interval: the new samples are projections of the edge's midpoints,
        // unwrapped next to their neighbours.
        let mut finer = Vec::with_capacity(samples.len() * 2);
        for w in samples.windows(2) {
            finer.push(w[0]);
            let t = (w[0].0 + w[1].0) / 2.0;
            let p = curve.point_at(t);
            let mut uv = surface.param_of(&p);
            let (up, vp) = surf.periods;
            if surf.is_singular(&p) {
                uv.x = w[0].1.x;
            }
            if let Some(p) = up {
                uv.x = unwrap(uv.x, w[0].1.x, p);
            }
            if let Some(p) = vp {
                uv.y = unwrap(uv.y, w[0].1.y, p);
            }
            finer.push((t, uv));
        }
        finer.push(*samples.last().unwrap_or(&samples[0]));
        samples = finer;
        floor = floor.max(gap(&samples));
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
    let degree = bs.degree as usize;
    let mut knots = full_knots(&bs.knots, &bs.multiplicities);
    let weight = |i: usize| bs.weights.get(i).copied().unwrap_or(1.0);
    let mut rows: Vec<Vec<f64>> = bs
        .control_points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let w = weight(i);
            vec![p.x * w, p.y * w, p.z * w, w]
        })
        .collect();
    check_counts(&knots, rows.len(), degree)?;
    crate::clamp::clamp(&mut knots, &mut rows, degree);
    let kv = KnotVector::new(degree, knots).map_err(|e| StepError::Invalid(e.to_string()))?;
    let pts: Vec<Vector3> = rows
        .iter()
        .map(|r| Vector3::new(r[0] / r[3], r[1] / r[3], r[2] / r[3]))
        .collect();
    let weights: Vec<f64> = rows.iter().map(|r| r[3]).collect();
    NurbsCurve3::new(kv, pts, weights).map_err(|e| StepError::Invalid(e.to_string()))
}

/// A closed curve started at `t` instead of at its own start: the piece after `t` then
/// the piece before it, joined where the curve closes. The parameter runs from `t` over
/// the same length as before.
fn rotate_closed(c: &NurbsCurve3, t: f64) -> Result<NurbsCurve3, StepError> {
    let err = |e: c360_geometry::GeometryError| StepError::Invalid(e.to_string());
    let (before, after) = c.split(t).map_err(err)?;
    let p = c.knots().degree();
    let dom = c.param_range();
    let shift = dom.max - dom.min;
    // Knots: the piece after t, with its end knot once less (multiplicity p at the
    // joint), then the piece before t moved past it, without its p + 1 start knots.
    let ka = after.knots().knots();
    let kb = before.knots().knots();
    let mut knots: Vec<f64> = ka[..ka.len() - 1].to_vec();
    knots.extend(kb[p + 1..].iter().map(|k| k + shift));
    // The joint's control point is shared; scale the second piece's weights so its
    // first weight matches (a constant factor does not change a rational curve).
    let wa = after.weights();
    let wb = before.weights();
    let scale = wa[wa.len() - 1] / wb[0];
    let mut points = after.control_points().to_vec();
    points.extend_from_slice(&before.control_points()[1..]);
    let mut weights = wa.to_vec();
    weights.extend(wb[1..].iter().map(|w| w * scale));
    NurbsCurve3::new(KnotVector::new(p, knots).map_err(err)?, points, weights).map_err(err)
}

fn full_knots(knots: &[f64], mults: &[u32]) -> Vec<f64> {
    knots
        .iter()
        .zip(mults)
        .flat_map(|(k, m)| std::iter::repeat_n(*k, *m as usize))
        .collect()
}

fn check_counts(knots: &[f64], points: usize, degree: usize) -> Result<(), StepError> {
    if points <= degree || knots.len() != points + degree + 1 {
        return Err(StepError::Invalid(format!(
            "a B-spline of degree {degree} with {points} control points and {} knots",
            knots.len()
        )));
    }
    if knots.windows(2).any(|w| {
        w[1].partial_cmp(&w[0])
            .is_none_or(std::cmp::Ordering::is_lt)
    }) {
        return Err(StepError::Invalid(
            "B-spline knots are not increasing".into(),
        ));
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_curve_can_start_anywhere() {
        let circle = Circle3 {
            frame: Frame3::from_normal(Point3::new(1.0, 2.0, 3.0), Vector3::z()).unwrap(),
            radius: 4.0,
        };
        let c = NurbsCurve3::circular_arc(&circle, Interval::new(0.0, TAU)).unwrap();
        let d = c.param_range();
        let t = d.min + 0.37 * d.length();
        let r = rotate_closed(&c, t).unwrap();
        let rd = r.param_range();
        assert!((rd.length() - d.length()).abs() < 1e-12);
        let p = |c: &NurbsCurve3, t: f64| Point3::from(c.point(t));
        assert!((p(&r, rd.min) - p(&c, t)).norm() < 1e-12);
        assert!((p(&r, rd.max) - p(&c, t)).norm() < 1e-12);
        // Every point of the rotated curve is on the circle, and it is the same curve
        // shifted along its parameter.
        for i in 0..=50 {
            let s = rd.min + rd.length() * f64::from(i) / 50.0;
            let q = p(&r, s);
            assert!(((q - circle.frame.origin).norm() - 4.0).abs() < 1e-12);
            let orig = if s <= d.max { s } else { s - d.length() };
            assert!((q - p(&c, orig)).norm() < 1e-9, "s={s}");
        }
    }
}
