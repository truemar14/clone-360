//! Geometry behind Measure and Properties: what a picked entity is, its size, and the
//! distance and angle between two of them.
//!
//! Faces and edges are measured on a fine tessellation, so planar faces and straight
//! edges are exact and curved ones are within the tessellation's chordal tolerance.
//! Body volume, area and centre of mass come from the kernel's mass properties (exact
//! for polyhedra, Richardson-extrapolated for curved solids). Construction planes and
//! axes are infinite.

use c360_core_math::{Matrix3, Point3, UnitVector3, Vector3};
use c360_kernel::{BodyMesh, ModelingKernel, TessellationParams};
use c360_model::{BodyId, Regeneration};

use crate::design::{self, OriginItem};
use crate::selection::{EntityKind, EntityRef};

/// The geometry of a measured entity.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A single point (vertex, origin point).
    Point(Point3),
    /// A polyline (edge), at least two points.
    Polyline(Vec<Point3>),
    /// Triangles (face, body).
    Triangles(Vec<[Point3; 3]>),
    /// An infinite plane.
    Plane {
        /// A point on the plane.
        origin: Point3,
        /// Its normal.
        normal: UnitVector3,
    },
    /// An infinite line.
    Line {
        /// A point on the line.
        origin: Point3,
        /// Its direction.
        direction: UnitVector3,
    },
}

/// A measured quantity, in millimetres and radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Quantity {
    /// A length (mm).
    Length(f64),
    /// An area (mm²).
    Area(f64),
    /// A volume (mm³).
    Volume(f64),
    /// A position.
    Point(Point3),
    /// A direction (unit vector).
    Direction(Vector3),
}

/// One picked entity, measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    /// "Face", "Edge", "Vertex", a body's or plane's name.
    pub title: String,
    /// Its geometry.
    pub shape: Shape,
    /// What it measures on its own, labelled.
    pub facts: Vec<(&'static str, Quantity)>,
    /// The normal of a flat face or plane.
    pub normal: Option<UnitVector3>,
    /// The direction of a straight edge or axis.
    pub direction: Option<UnitVector3>,
}

/// The relation between two measured entities.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Relation {
    /// Minimum distance.
    pub distance: f64,
    /// The closest point on the first entity.
    pub from: Point3,
    /// The closest point on the second entity.
    pub to: Point3,
    /// The angle between them (0..=90°), when both have a direction or normal.
    pub angle: Option<f64>,
}

/// Mass properties of one or more bodies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassSummary {
    /// Volume (mm³).
    pub volume: f64,
    /// Surface area (mm²).
    pub area: f64,
    /// Centre of mass.
    pub centroid: Point3,
    /// Inertia tensor about the centre of mass, per unit density (mm⁵).
    pub inertia: Matrix3,
}

/// Tessellation tolerances for measuring a body: much finer than the viewport's.
fn fine_params(body: &c360_model::Body) -> TessellationParams {
    let b = body.solid.bounding_box();
    let diagonal = if b.is_empty() { 0.0 } else { b.diagonal() };
    TessellationParams {
        chord_tolerance: (1e-5 * diagonal).max(1e-4),
        angle_tolerance: 2f64.to_radians(),
    }
}

/// Fine tessellations of bodies, computed on first use.
#[derive(Debug, Default)]
pub struct MeshCache {
    revision: u64,
    meshes: Vec<(BodyId, BodyMesh)>,
}

impl MeshCache {
    fn get(
        &mut self,
        regen: &Regeneration,
        kernel: &dyn ModelingKernel,
        body: BodyId,
    ) -> Option<&BodyMesh> {
        if self.revision != regen.revision {
            self.revision = regen.revision;
            self.meshes.clear();
        }
        if !self.meshes.iter().any(|(b, _)| *b == body) {
            let b = regen.body(body)?;
            let mesh = kernel.tessellate(&b.solid, &fine_params(b)).ok()?;
            self.meshes.push((body, mesh));
        }
        self.meshes.iter().find(|(b, _)| *b == body).map(|(_, m)| m)
    }
}

fn p3(p: [f64; 3]) -> Point3 {
    Point3::new(p[0], p[1], p[2])
}

impl Shape {
    /// The shape moved by a rigid motion.
    fn moved(&self, xf: &c360_core_math::Rigid3) -> Self {
        match self {
            Self::Point(p) => Self::Point(xf * p),
            Self::Polyline(ps) => Self::Polyline(ps.iter().map(|p| xf * p).collect()),
            Self::Triangles(ts) => Self::Triangles(ts.iter().map(|t| t.map(|p| xf * p)).collect()),
            Self::Plane { origin, normal } => Self::Plane {
                origin: xf * origin,
                normal: xf * normal,
            },
            Self::Line { origin, direction } => Self::Line {
                origin: xf * origin,
                direction: xf * direction,
            },
        }
    }
}

impl Measured {
    /// The measurement of the same entity moved by a rigid motion (another placed copy
    /// of its component).
    fn moved(mut self, xf: &c360_core_math::Rigid3) -> Self {
        self.shape = self.shape.moved(xf);
        for (_, q) in &mut self.facts {
            match q {
                Quantity::Point(p) => *p = xf * *p,
                Quantity::Direction(d) => *d = xf * *d,
                _ => {}
            }
        }
        self.normal = self.normal.map(|n| xf * n);
        self.direction = self.direction.map(|d| xf * d);
        self
    }
}

/// Measure one entity. `name` gives browser names of bodies and features. A pick on
/// another placed copy of a component is measured where that copy is.
pub fn measure(
    entity: EntityRef,
    regen: &Regeneration,
    kernel: &dyn ModelingKernel,
    cache: &mut MeshCache,
    name: impl Fn(EntityRef) -> String,
) -> Option<Measured> {
    let measured = measure_stored(entity, regen, kernel, cache, name)?;
    if entity.instance == 0 {
        return Some(measured);
    }
    let body = match entity.kind {
        EntityKind::Body => design::node_body(entity.id),
        _ => design::topo_of(entity).map(|(b, _)| b),
    }?;
    let component = regen
        .body(body)
        .map(|b| b.component)
        .or_else(|| regen.mesh(body).map(|m| m.component))?;
    Some(measured.moved(&regen.instance_offset(component, entity.instance as usize)))
}

fn measure_stored(
    entity: EntityRef,
    regen: &Regeneration,
    kernel: &dyn ModelingKernel,
    cache: &mut MeshCache,
    name: impl Fn(EntityRef) -> String,
) -> Option<Measured> {
    match entity.kind {
        EntityKind::Face | EntityKind::Edge | EntityKind::Vertex => {
            let (body, index) = design::topo_of(entity)?;
            let mesh = cache.get(regen, kernel, body)?;
            match entity.kind {
                EntityKind::Face => {
                    let face = mesh.faces.iter().find(|f| f.face.index() == index)?;
                    let triangles: Vec<[Point3; 3]> = face
                        .triangles
                        .iter()
                        .map(|t| t.map(|i| face.positions[i as usize]))
                        .collect();
                    Some(face_measure(triangles))
                }
                EntityKind::Edge => {
                    let edge = mesh.edges.iter().find(|e| e.edge.index() == index)?;
                    Some(edge_measure(edge.points.clone()))
                }
                _ => {
                    // Vertex ids are the renderer's markers: the ends of open edges, in
                    // the order `MeshData::from_body_mesh` meets them.
                    let markers = c360_render::MeshData::from_body_mesh(mesh).vertices;
                    let p = markers.iter().find(|v| v.id == index)?.position;
                    Some(point_measure("Vertex", p))
                }
            }
        }
        EntityKind::Body => {
            let body = design::node_body(entity.id)?;
            let title = name(entity);
            if let Some(b) = regen.body(body) {
                let mesh = cache.get(regen, kernel, body)?;
                let triangles: Vec<[Point3; 3]> = mesh.triangles().collect();
                let props = kernel
                    .mass_properties(&b.solid, c360_core_math::Tolerance::DEFAULT)
                    .ok()?;
                Some(body_measure(
                    title,
                    triangles,
                    props.volume,
                    props.area,
                    props.centroid,
                ))
            } else {
                let m = &regen.mesh(body)?.mesh;
                let triangles: Vec<[Point3; 3]> = (0..m.triangles.len())
                    .map(|i| m.triangle(i).map(p3))
                    .collect();
                let mass = mesh_mass(&triangles);
                Some(body_measure(
                    title,
                    triangles,
                    mass.volume,
                    mass.area,
                    mass.centroid,
                ))
            }
        }
        EntityKind::Construction => {
            let title = name(entity);
            if let Some(item) = design::origin_item(entity.id) {
                return Some(match item {
                    OriginItem::Point => point_measure("Origin", Point3::origin()),
                    OriginItem::Axis(axis) => {
                        let d = UnitVector3::new_normalize(
                            c360_model::regen::origin_axis_direction(axis),
                        );
                        line_measure(title, Point3::origin(), d)
                    }
                    OriginItem::Plane(plane) => {
                        let f = c360_model::regen::origin_plane_frame(plane);
                        plane_measure(title, f.origin, f.z)
                    }
                });
            }
            let feature = design::node_feature(entity.id)?;
            if let Some(f) = regen.planes.get(&feature) {
                return Some(plane_measure(title, f.origin, f.z));
            }
            if let Some(a) = regen.axes.get(&feature) {
                return Some(line_measure(title, a.origin, a.direction));
            }
            let p = regen.points.get(&feature)?;
            Some(point_measure(&title, *p))
        }
        _ => None,
    }
}

/// The frame of a plane reference in the current regeneration: an origin plane, a
/// construction plane, or a planar face (normal pointing out of the body).
pub fn plane_frame(
    r: &c360_model::PlaneRef,
    regen: &Regeneration,
) -> Option<c360_core_math::Frame3> {
    match r {
        c360_model::PlaneRef::Origin { plane, .. } => {
            Some(c360_model::regen::origin_plane_frame(*plane))
        }
        c360_model::PlaneRef::Construction(f) => regen.planes.get(f).copied(),
        c360_model::PlaneRef::Face(t) => {
            let (body, face, _) = regen.resolve_face(t)?;
            let solid = &regen.body(body)?.solid;
            match solid.face_surface(face)? {
                c360_topology::geom::FaceSurface::Plane(p) => {
                    let z = if solid.face(face).same_sense {
                        p.frame.z
                    } else {
                        -p.frame.z
                    };
                    c360_core_math::Frame3::new(
                        p.frame.origin,
                        z.into_inner(),
                        p.frame.x.into_inner(),
                    )
                }
                _ => None,
            }
        }
    }
}

fn point_measure(title: &str, p: Point3) -> Measured {
    Measured {
        title: title.to_owned(),
        shape: Shape::Point(p),
        facts: vec![("Position", Quantity::Point(p))],
        normal: None,
        direction: None,
    }
}

fn plane_measure(title: String, origin: Point3, normal: UnitVector3) -> Measured {
    Measured {
        title,
        shape: Shape::Plane { origin, normal },
        facts: vec![("Normal", Quantity::Direction(normal.into_inner()))],
        normal: Some(normal),
        direction: None,
    }
}

fn line_measure(title: String, origin: Point3, direction: UnitVector3) -> Measured {
    Measured {
        title,
        shape: Shape::Line { origin, direction },
        facts: vec![("Direction", Quantity::Direction(direction.into_inner()))],
        normal: None,
        direction: Some(direction),
    }
}

/// A face: area, centroid and, when it is flat, its normal.
pub fn face_measure(triangles: Vec<[Point3; 3]>) -> Measured {
    let (area, centroid) = area_centroid(&triangles);
    let normal = flat_normal(&triangles);
    let mut facts = vec![("Area", Quantity::Area(area))];
    if let Some(n) = normal {
        facts.push(("Normal", Quantity::Direction(n.into_inner())));
    }
    facts.push(("Centroid", Quantity::Point(centroid)));
    Measured {
        title: if normal.is_some() {
            "Planar face"
        } else {
            "Face"
        }
        .to_owned(),
        shape: Shape::Triangles(triangles),
        facts,
        normal,
        direction: None,
    }
}

/// An edge: length, end points and, when it is straight, its direction.
pub fn edge_measure(points: Vec<Point3>) -> Measured {
    let length: f64 = points.windows(2).map(|w| (w[1] - w[0]).norm()).sum();
    let direction = straight_direction(&points);
    let mut facts = vec![("Length", Quantity::Length(length))];
    if let Some(d) = direction {
        facts.push(("Direction", Quantity::Direction(d.into_inner())));
    }
    let closed = points.len() > 2 && (points[0] - points[points.len() - 1]).norm() < 1e-9;
    if !closed {
        facts.push(("Start", Quantity::Point(points[0])));
        facts.push(("End", Quantity::Point(points[points.len() - 1])));
    }
    Measured {
        title: if direction.is_some() {
            "Line edge"
        } else {
            "Edge"
        }
        .to_owned(),
        shape: Shape::Polyline(points),
        facts,
        normal: None,
        direction,
    }
}

fn body_measure(
    title: String,
    triangles: Vec<[Point3; 3]>,
    volume: f64,
    area: f64,
    centroid: Point3,
) -> Measured {
    Measured {
        title,
        shape: Shape::Triangles(triangles),
        facts: vec![
            ("Volume", Quantity::Volume(volume)),
            ("Area", Quantity::Area(area)),
            ("Center of Mass", Quantity::Point(centroid)),
        ],
        normal: None,
        direction: None,
    }
}

fn area_centroid(triangles: &[[Point3; 3]]) -> (f64, Point3) {
    let mut area = 0.0;
    let mut moment = Vector3::zeros();
    for [a, b, c] in triangles {
        let t = 0.5 * (b - a).cross(&(c - a)).norm();
        area += t;
        moment += (a.coords + b.coords + c.coords) * (t / 3.0);
    }
    let centroid = if area > 0.0 {
        Point3::from(moment / area)
    } else {
        triangles.first().map_or(Point3::origin(), |t| t[0])
    };
    (area, centroid)
}

/// The common normal of triangles that all lie in one plane.
fn flat_normal(triangles: &[[Point3; 3]]) -> Option<UnitVector3> {
    let mut sum = Vector3::zeros();
    for [a, b, c] in triangles {
        sum += (b - a).cross(&(c - a));
    }
    let n = UnitVector3::try_new(sum, 1e-12)?;
    let origin = triangles.first()?[0];
    let scale = triangles
        .iter()
        .flatten()
        .map(|p| (p - origin).norm())
        .fold(1.0_f64, f64::max);
    triangles
        .iter()
        .flatten()
        .all(|p| (p - origin).dot(&n).abs() <= 1e-9 * scale)
        .then_some(n)
}

/// The direction of a polyline whose points all lie on one line.
fn straight_direction(points: &[Point3]) -> Option<UnitVector3> {
    let (first, last) = (points.first()?, points.last()?);
    let d = UnitVector3::try_new(last - first, 1e-12)?;
    let scale = (last - first).norm();
    points
        .iter()
        .all(|p| (p - first).cross(&d).norm() <= 1e-9 * scale.max(1.0))
        .then_some(d)
}

/// Volume, area, centroid and inertia of a closed, outward-wound triangle mesh by the
/// divergence theorem.
pub fn mesh_mass(triangles: &[[Point3; 3]]) -> MassSummary {
    let reference = triangles
        .iter()
        .flatten()
        .fold(Vector3::zeros(), |s, p| s + p.coords)
        / (3 * triangles.len()).max(1) as f64;
    let mut volume = 0.0;
    let mut area = 0.0;
    let mut first = Vector3::zeros();
    // Second moments ∫ x_i x_j dV about the reference point.
    let mut second = Matrix3::zeros();
    for t in triangles {
        let [a, b, c] = t.map(|p| p.coords - reference);
        area += 0.5 * (b - a).cross(&(c - a)).norm();
        let v = a.dot(&b.cross(&c)) / 6.0;
        volume += v;
        first += (a + b + c) * (v / 4.0);
        // For a tetrahedron (0, a, b, c): ∫ x xᵀ = v/20 (aaᵀ + bbᵀ + ccᵀ + (a+b+c)(a+b+c)ᵀ).
        let s = a + b + c;
        second += (a * a.transpose() + b * b.transpose() + c * c.transpose() + s * s.transpose())
            * (v / 20.0);
    }
    let offset = if volume.abs() > 0.0 {
        first / volume
    } else {
        Vector3::zeros()
    };
    // Shift second moments to the centroid, then inertia = tr(S)·I − S.
    let s = second - offset * offset.transpose() * volume;
    let inertia = Matrix3::identity() * s.trace() - s;
    MassSummary {
        volume,
        area,
        centroid: Point3::from(reference + offset),
        inertia,
    }
}

// ------------------------------------------------------------------ distances

/// Closest point to `p` on triangle `abc` (Ericson, Real-Time Collision Detection 5.1.5).
fn closest_on_triangle(p: Point3, a: Point3, b: Point3, c: Point3) -> Point3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(&ap);
    let d2 = ac.dot(&ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(&bp);
    let d4 = ac.dot(&bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let d5 = ab.dot(&cp);
    let d6 = ac.dot(&cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = va + vb + vc;
    if denom.abs() < f64::MIN_POSITIVE {
        // Degenerate triangle: fall back to its edges.
        return [(a, b), (b, c), (c, a)]
            .into_iter()
            .map(|(s, e)| closest_on_segment(p, s, e))
            .min_by(|x, y| (x - p).norm().total_cmp(&(y - p).norm()))
            .unwrap_or(a);
    }
    let v = vb / denom;
    let w = vc / denom;
    a + ab * v + ac * w
}

fn closest_on_segment(p: Point3, a: Point3, b: Point3) -> Point3 {
    let ab = b - a;
    let len2 = ab.norm_squared();
    if len2 == 0.0 {
        return a;
    }
    a + ab * ((p - a).dot(&ab) / len2).clamp(0.0, 1.0)
}

/// Closest points between segments `p1q1` and `p2q2` (Ericson 5.1.9).
fn segment_segment(p1: Point3, q1: Point3, p2: Point3, q2: Point3) -> (Point3, Point3) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.norm_squared();
    let e = d2.norm_squared();
    let f = d2.dot(&r);
    let eps = 1e-24;
    let (s, t);
    if a <= eps && e <= eps {
        return (p1, p2);
    }
    if a <= eps {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(&r);
        if e <= eps {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(&d2);
            let denom = a * e - b * b;
            let mut s0 = if denom > eps {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    (p1 + d1 * s, p2 + d2 * t)
}

/// Where segment `pq` crosses triangle `abc`, if it does.
fn segment_hits_triangle(p: Point3, q: Point3, a: Point3, b: Point3, c: Point3) -> Option<Point3> {
    let n = (b - a).cross(&(c - a));
    let dp = (p - a).dot(&n);
    let dq = (q - a).dot(&n);
    if dp * dq > 0.0 || (dp - dq).abs() < f64::MIN_POSITIVE {
        return None;
    }
    let x = p + (q - p) * (dp / (dp - dq));
    let inside = [(a, b), (b, c), (c, a)]
        .iter()
        .all(|(s, e)| (e - s).cross(&(x - s)).dot(&n) >= -1e-12 * n.norm_squared());
    inside.then_some(x)
}

/// Primitive pieces of a bounded shape.
enum Piece {
    Point(Point3),
    Segment(Point3, Point3),
    Triangle(Point3, Point3, Point3),
}

impl Piece {
    fn bounds(&self) -> (Point3, Point3) {
        let pts: &[Point3] = match self {
            Piece::Point(p) => std::slice::from_ref(p),
            Piece::Segment(a, b) => &[*a, *b],
            Piece::Triangle(a, b, c) => &[*a, *b, *c],
        };
        let mut lo = pts[0];
        let mut hi = pts[0];
        for p in pts {
            lo = lo.inf(p);
            hi = hi.sup(p);
        }
        (lo, hi)
    }
}

fn pieces(shape: &Shape) -> Vec<Piece> {
    match shape {
        Shape::Point(p) => vec![Piece::Point(*p)],
        Shape::Polyline(pts) => pts.windows(2).map(|w| Piece::Segment(w[0], w[1])).collect(),
        Shape::Triangles(ts) => ts
            .iter()
            .map(|t| Piece::Triangle(t[0], t[1], t[2]))
            .collect(),
        Shape::Plane { .. } | Shape::Line { .. } => Vec::new(),
    }
}

fn piece_distance(x: &Piece, y: &Piece) -> (Point3, Point3) {
    use Piece::{Point as P, Segment as S, Triangle as T};
    let best = |cands: &mut dyn Iterator<Item = (Point3, Point3)>| {
        cands
            .min_by(|a, b| (a.1 - a.0).norm().total_cmp(&(b.1 - b.0).norm()))
            .expect("at least one candidate")
    };
    match (x, y) {
        (P(p), P(q)) => (*p, *q),
        (P(p), S(a, b)) => (*p, closest_on_segment(*p, *a, *b)),
        (S(..), P(_)) | (T(..), P(_)) | (T(..), S(..)) => {
            let (a, b) = piece_distance(y, x);
            (b, a)
        }
        (P(p), T(a, b, c)) => (*p, closest_on_triangle(*p, *a, *b, *c)),
        (S(p1, q1), S(p2, q2)) => segment_segment(*p1, *q1, *p2, *q2),
        (S(p, q), T(a, b, c)) => {
            if let Some(x) = segment_hits_triangle(*p, *q, *a, *b, *c) {
                return (x, x);
            }
            best(
                &mut [
                    (*p, closest_on_triangle(*p, *a, *b, *c)),
                    (*q, closest_on_triangle(*q, *a, *b, *c)),
                    segment_segment(*p, *q, *a, *b),
                    segment_segment(*p, *q, *b, *c),
                    segment_segment(*p, *q, *c, *a),
                ]
                .into_iter(),
            )
        }
        (T(a, b, c), T(d, e, f)) => {
            let edges_x = [(*a, *b), (*b, *c), (*c, *a)];
            let edges_y = [(*d, *e), (*e, *f), (*f, *d)];
            best(
                &mut edges_x
                    .into_iter()
                    .map(|(s, t)| piece_distance(&S(s, t), y))
                    .chain(edges_y.into_iter().map(|(s, t)| {
                        let (q, p) = piece_distance(&S(s, t), x);
                        (p, q)
                    })),
            )
        }
    }
}

fn box_gap(a: &(Point3, Point3), b: &(Point3, Point3)) -> f64 {
    let mut d2 = 0.0;
    for k in 0..3 {
        let gap = (b.0[k] - a.1[k]).max(a.0[k] - b.1[k]).max(0.0);
        d2 += gap * gap;
    }
    d2.sqrt()
}

/// A bounding volume hierarchy over pieces, so that the distance between two
/// finely tessellated shapes does not compare every pair of pieces.
struct Bvh {
    nodes: Vec<BvhNode>,
    order: Vec<usize>,
}

struct BvhNode {
    bounds: (Point3, Point3),
    /// Leaf: `order[first..first + count]`. Inner: children at `first` and `first + 1`.
    first: usize,
    count: usize,
}

impl Bvh {
    const LEAF: usize = 8;

    fn new(items: &[Piece]) -> Bvh {
        let bounds: Vec<_> = items.iter().map(Piece::bounds).collect();
        let mut tree = Bvh {
            nodes: Vec::with_capacity(2 * items.len() / Self::LEAF + 1),
            order: (0..items.len()).collect(),
        };
        if !items.is_empty() {
            tree.nodes.push(BvhNode {
                bounds: (Point3::origin(), Point3::origin()),
                first: 0,
                count: 0,
            });
            tree.build(0, 0, items.len(), &bounds);
        }
        tree
    }

    fn build(&mut self, node: usize, start: usize, end: usize, bounds: &[(Point3, Point3)]) {
        let slice = &mut self.order[start..end];
        let mut lo = bounds[slice[0]].0;
        let mut hi = bounds[slice[0]].1;
        for &i in slice.iter() {
            lo = lo.inf(&bounds[i].0);
            hi = hi.sup(&bounds[i].1);
        }
        self.nodes[node].bounds = (lo, hi);
        if end - start <= Self::LEAF {
            self.nodes[node].first = start;
            self.nodes[node].count = end - start;
            return;
        }
        let extent = hi - lo;
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };
        let centre = |i: usize| bounds[i].0[axis] + bounds[i].1[axis];
        let mid = (end - start) / 2;
        slice.select_nth_unstable_by(mid, |&a, &b| centre(a).total_cmp(&centre(b)));
        let left = self.nodes.len();
        for _ in 0..2 {
            self.nodes.push(BvhNode {
                bounds: (lo, hi),
                first: 0,
                count: 0,
            });
        }
        self.nodes[node].first = left;
        self.build(left, start, start + mid, bounds);
        self.build(left + 1, start + mid, end, bounds);
    }

    /// Lowers `best` to the closest approach between `x` and the pieces of the tree.
    fn nearest(&self, x: &Piece, items: &[Piece], best: &mut (f64, Point3, Point3)) {
        if self.nodes.is_empty() {
            return;
        }
        let bx = x.bounds();
        let mut stack = vec![0usize];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n];
            if box_gap(&bx, &node.bounds) >= best.0 {
                continue;
            }
            if node.count > 0 {
                for &i in &self.order[node.first..node.first + node.count] {
                    let y = &items[i];
                    if box_gap(&bx, &y.bounds()) >= best.0 {
                        continue;
                    }
                    let (p, q) = piece_distance(x, y);
                    let d = (q - p).norm();
                    if d < best.0 {
                        *best = (d, p, q);
                    }
                }
            } else {
                let (l, r) = (node.first, node.first + 1);
                let gl = box_gap(&bx, &self.nodes[l].bounds);
                let gr = box_gap(&bx, &self.nodes[r].bounds);
                // Visit the nearer child first (it is popped first).
                if gl <= gr {
                    stack.push(r);
                    stack.push(l);
                } else {
                    stack.push(l);
                    stack.push(r);
                }
            }
        }
    }
}

/// All points of a bounded shape.
fn points(shape: &Shape) -> Vec<Point3> {
    match shape {
        Shape::Point(p) => vec![*p],
        Shape::Polyline(pts) => pts.clone(),
        Shape::Triangles(ts) => ts.iter().flatten().copied().collect(),
        Shape::Plane { origin, .. } | Shape::Line { origin, .. } => vec![*origin],
    }
}

/// Minimum distance between two shapes and the points that realise it.
pub fn distance(a: &Shape, b: &Shape) -> (f64, Point3, Point3) {
    let result = |p: Point3, q: Point3| ((q - p).norm(), p, q);
    match (a, b) {
        (
            Shape::Plane { origin, normal },
            Shape::Plane {
                origin: o2,
                normal: n2,
            },
        ) => {
            if normal.cross(n2).norm() < 1e-12 {
                let d = (o2 - origin).dot(normal);
                result(*o2 - normal.into_inner() * d, *o2)
            } else {
                result(*origin, *origin)
            }
        }
        (
            Shape::Plane { origin, normal },
            Shape::Line {
                origin: o2,
                direction,
            },
        ) => {
            let along = direction.dot(normal);
            if along.abs() < 1e-12 {
                let d = (o2 - origin).dot(normal);
                result(*o2 - normal.into_inner() * d, *o2)
            } else {
                let t = (origin - o2).dot(normal) / along;
                let x = o2 + direction.into_inner() * t;
                result(x, x)
            }
        }
        (Shape::Line { .. }, Shape::Plane { .. }) => {
            let (d, p, q) = distance(b, a);
            (d, q, p)
        }
        (Shape::Plane { origin, normal }, other) => {
            let mut below = f64::INFINITY;
            let mut above = f64::NEG_INFINITY;
            let mut nearest = (f64::INFINITY, *origin);
            for p in points(other) {
                let d = (p - origin).dot(normal);
                below = below.min(d);
                above = above.max(d);
                if d.abs() < nearest.0 {
                    nearest = (d.abs(), p);
                }
            }
            let p = nearest.1;
            let d = (p - origin).dot(normal);
            let on_plane = p - normal.into_inner() * d;
            if below <= 0.0 && above >= 0.0 {
                // The shape crosses the plane.
                return result(on_plane, on_plane);
            }
            result(on_plane, p)
        }
        (_, Shape::Plane { .. }) => {
            let (d, p, q) = distance(b, a);
            (d, q, p)
        }
        (Shape::Line { origin, direction }, other) => {
            // An infinite line, as a segment far longer than anything around it.
            let pts = points(other);
            let centre = pts.iter().fold(Vector3::zeros(), |s, p| s + p.coords) / pts.len() as f64;
            let reach = pts
                .iter()
                .map(|p| (p - origin).norm())
                .fold((Point3::from(centre) - origin).norm(), f64::max)
                * 4.0
                + 1e6;
            let t = (Point3::from(centre) - origin).dot(direction);
            let mid = origin + direction.into_inner() * t;
            let seg = Shape::Polyline(vec![
                mid - direction.into_inner() * reach,
                mid + direction.into_inner() * reach,
            ]);
            distance(&seg, other)
        }
        (_, Shape::Line { .. }) => {
            let (d, p, q) = distance(b, a);
            (d, q, p)
        }
        _ => {
            let xs = pieces(a);
            let ys = pieces(b);
            let tree = Bvh::new(&ys);
            let mut best = (f64::INFINITY, Point3::origin(), Point3::origin());
            for x in &xs {
                tree.nearest(x, &ys, &mut best);
            }
            best
        }
    }
}

/// The angle between two measured entities (0..=90°), if both have an orientation.
pub fn angle(a: &Measured, b: &Measured) -> Option<f64> {
    let acute = |u: &UnitVector3, v: &UnitVector3| u.dot(v).abs().clamp(0.0, 1.0).acos();
    match (a.normal, a.direction, b.normal, b.direction) {
        (Some(n), _, Some(m), _) => Some(acute(&n, &m)),
        (_, Some(d), _, Some(e)) => Some(acute(&d, &e)),
        (Some(n), _, _, Some(d)) | (_, Some(d), Some(n), _) => {
            Some(std::f64::consts::FRAC_PI_2 - acute(&n, &d))
        }
        _ => None,
    }
}

/// Distance and angle between two measured entities.
pub fn relate(a: &Measured, b: &Measured) -> Relation {
    let (distance, from, to) = distance(&a.shape, &b.shape);
    Relation {
        distance,
        from,
        to,
        angle: angle(a, b),
    }
}

/// Combined mass properties of `bodies` (solid and mesh bodies), and the
/// bodies whose properties could not be computed (left out of the sum).
pub fn mass_summary(
    regen: &Regeneration,
    kernel: &dyn ModelingKernel,
    bodies: &[BodyId],
) -> (Option<MassSummary>, Vec<BodyId>) {
    let mut parts = Vec::new();
    let mut failed = Vec::new();
    for &id in bodies {
        if let Some(b) = regen.body(id) {
            match kernel.mass_properties(&b.solid, c360_core_math::Tolerance::DEFAULT) {
                Ok(p) => parts.push(MassSummary {
                    volume: p.volume,
                    area: p.area,
                    centroid: p.centroid,
                    inertia: p.inertia,
                }),
                Err(e) => {
                    log::warn!("mass properties of {id:?} failed: {e}");
                    failed.push(id);
                }
            }
        } else if let Some(m) = regen.mesh(id) {
            let triangles: Vec<[Point3; 3]> = (0..m.mesh.triangles.len())
                .map(|i| m.mesh.triangle(i).map(p3))
                .collect();
            parts.push(mesh_mass(&triangles));
        }
    }
    if parts.is_empty() {
        return (None, failed);
    }
    let volume: f64 = parts.iter().map(|p| p.volume).sum();
    let area: f64 = parts.iter().map(|p| p.area).sum();
    let centroid = if volume.abs() > 0.0 {
        Point3::from(
            parts
                .iter()
                .fold(Vector3::zeros(), |s, p| s + p.centroid.coords * p.volume)
                / volume,
        )
    } else {
        parts[0].centroid
    };
    // Parallel axis theorem: move each body's inertia to the common centroid.
    let inertia = parts.iter().fold(Matrix3::zeros(), |acc, p| {
        let d = p.centroid - centroid;
        acc + p.inertia + (Matrix3::identity() * d.norm_squared() - d * d.transpose()) * p.volume
    });
    (
        Some(MassSummary {
            volume,
            area,
            centroid,
            inertia,
        }),
        failed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    /// A UV sphere of about `2 * n * n` triangles.
    fn sphere(centre: Point3, r: f64, n: usize) -> Vec<[Point3; 3]> {
        let at = |i: usize, j: usize| {
            let (t, p) = (
                std::f64::consts::PI * i as f64 / n as f64,
                std::f64::consts::TAU * j as f64 / n as f64,
            );
            centre + Vector3::new(t.sin() * p.cos(), t.sin() * p.sin(), t.cos()) * r
        };
        let mut out = Vec::new();
        for i in 0..n {
            for j in 0..n {
                out.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                out.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        out
    }

    #[test]
    fn distance_between_dense_meshes_is_fast() {
        // 2 × 45k triangles: the all-pairs loop would take about 2e9 steps.
        let a = Shape::Triangles(sphere(pt(0.0, 0.0, 0.0), 10.0, 150));
        let b = Shape::Triangles(sphere(pt(25.0, 0.0, 0.0), 10.0, 150));
        let started = std::time::Instant::now();
        let (d, p, q) = distance(&a, &b);
        assert!((d - 5.0).abs() < 0.01, "{d}");
        assert!((p.x - 10.0).abs() < 0.01 && (q.x - 15.0).abs() < 0.01);
        assert!(
            started.elapsed().as_secs_f64() < 20.0,
            "{:?}",
            started.elapsed()
        );
    }

    /// The 12 triangles of an axis-aligned box, wound outward.
    fn cuboid(lo: Point3, hi: Point3) -> Vec<[Point3; 3]> {
        let c = |i: usize| {
            pt(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            )
        };
        let quads = [
            [0, 2, 3, 1], // z = lo
            [4, 5, 7, 6], // z = hi
            [0, 1, 5, 4], // y = lo
            [2, 6, 7, 3], // y = hi
            [0, 4, 6, 2], // x = lo
            [1, 3, 7, 5], // x = hi
        ];
        quads
            .iter()
            .flat_map(|q| [[c(q[0]), c(q[1]), c(q[2])], [c(q[0]), c(q[2]), c(q[3])]])
            .collect()
    }

    #[test]
    fn mesh_mass_of_a_box_matches_hand_calculation() {
        let m = mesh_mass(&cuboid(pt(0.0, 0.0, 0.0), pt(40.0, 10.0, 20.0)));
        assert!((m.volume - 8000.0).abs() < 1e-9);
        assert!((m.area - 2.0 * (400.0 + 800.0 + 200.0)).abs() < 1e-9);
        assert!((m.centroid - pt(20.0, 5.0, 10.0)).norm() < 1e-12);
        // Ixx = m (b² + c²) / 12 with b = 10, c = 20.
        assert!((m.inertia[(0, 0)] - 8000.0 * (100.0 + 400.0) / 12.0).abs() < 1e-6);
        assert!((m.inertia[(1, 1)] - 8000.0 * (1600.0 + 400.0) / 12.0).abs() < 1e-6);
        assert!(m.inertia[(0, 1)].abs() < 1e-6);
    }

    #[test]
    fn distances_between_primitives() {
        let a = cuboid(pt(0.0, 0.0, 0.0), pt(10.0, 10.0, 10.0));
        let b = cuboid(pt(13.0, 4.0, 14.0), pt(20.0, 20.0, 20.0));
        let (d, p, q) = distance(&Shape::Triangles(a.clone()), &Shape::Triangles(b));
        assert!((d - 5.0).abs() < 1e-12, "{d}"); // dx 3, dz 4
        assert!((p.x - 10.0).abs() < 1e-12 && (q.x - 13.0).abs() < 1e-12);
        let (d, ..) = distance(
            &Shape::Point(pt(5.0, 5.0, 15.0)),
            &Shape::Triangles(a.clone()),
        );
        assert!((d - 5.0).abs() < 1e-12);
        let edge = Shape::Polyline(vec![pt(-5.0, 5.0, 5.0), pt(15.0, 5.0, 5.0)]);
        assert_eq!(
            distance(&edge, &Shape::Triangles(a.clone())).0,
            0.0,
            "it pierces"
        );
        let plane = Shape::Plane {
            origin: pt(0.0, 30.0, 0.0),
            normal: Vector3::y_axis(),
        };
        assert!((distance(&plane, &Shape::Triangles(a)).0 - 20.0).abs() < 1e-12);
        let line = Shape::Line {
            origin: Point3::origin(),
            direction: Vector3::x_axis(),
        };
        let (d, ..) = distance(&line, &Shape::Point(pt(1e3, 3.0, 4.0)));
        assert!((d - 5.0).abs() < 1e-9);
    }

    #[test]
    fn angles_between_faces_and_edges() {
        let floor = face_measure(vec![[pt(0., 0., 0.), pt(1., 0., 0.), pt(0., 0., -1.)]]);
        let wall = face_measure(vec![[pt(0., 0., 0.), pt(0., 1., 0.), pt(1., 0., 0.)]]);
        assert_eq!(floor.title, "Planar face");
        assert!((angle(&floor, &wall).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        let diagonal = edge_measure(vec![pt(0., 0., 0.), pt(1., 1., 0.)]);
        assert!((angle(&floor, &diagonal).unwrap() - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        let arc = edge_measure(vec![pt(0., 0., 0.), pt(1., 1., 0.), pt(2., 0., 0.)]);
        assert_eq!(arc.direction, None);
        assert_eq!(angle(&wall, &arc), None);
    }
}
