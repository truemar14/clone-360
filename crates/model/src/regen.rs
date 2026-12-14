//! Regeneration: run the timeline through the sketch solver and the modeling kernel.
//!
//! [`regenerate`] walks the timeline up to the rollback marker. Sketches are converted to
//! [`c360_sketch::Sketch`]es, solved, and split into closed regions; extrudes and revolves
//! turn those regions into kernel profiles, sweep them and combine the result with the
//! bodies built so far. A feature that fails is flagged with an error and skipped, and
//! the features after it still compute, as in Fusion 360.
//!
//! The result, a [`Regeneration`], is a cache: everything in it can be rebuilt from the
//! document, so it is never saved.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

mod construct;
pub use construct::{line_plane_intersection, plane_intersection};
mod project;
pub use project::project_edge;

use c360_core_math::nalgebra::{Isometry3, UnitQuaternion};
use c360_core_math::{Aabb3, Frame3, Point2, Point3, Rigid3, Similarity3, Tolerance, Vector3};
use c360_geometry::Circle2;
use c360_kernel::{
    Axis, BooleanOp, Extent, KernelError, ModelingKernel, Profile as KernelProfile,
    ProfileCurve as KernelCurve, ProfileSegment, Region, Solid, SourceTag,
};
use c360_sketch::{
    Constraint, ConstraintId, ConstraintSolver, Dimension as SketchValue, Entity, EntityId,
    EntityKind, Profile as SketchProfile, ProfileLoop, Sketch, SketchPlane, SolveReport,
    SolveRequest, SolveStatus, Solver,
};

mod modify;
pub mod names;

use names::{FaceNames, Named};
mod features;
pub mod joints;

use crate::document::Document;
use crate::feature::{
    BodyOperation, ExtrudeExtent, ExtrudeFeature, ExtrudeStart, FeatureKind, RevolveExtent,
    RevolveFeature,
};
use crate::ids::{BodyId, ComponentId, FeatureId, SketchEntityId};
use crate::naming::{AxisRef, OriginAxis, OriginPlane, PlaneRef};
use crate::sketch::{
    DimensionKind, ProfileRef, SketchConstraint, SketchCurve, SketchData, SketchEntity,
};

/// How a feature came out of the last regeneration.
#[derive(Debug, Clone, PartialEq)]
pub enum FeatureStatus {
    /// Computed fine.
    Ok,
    /// Computed, with something the user should know.
    Warning(String),
    /// Failed; the feature contributed nothing.
    Error(String),
    /// Skipped because it is suppressed.
    Suppressed,
    /// Skipped because it is after the rollback marker.
    RolledBack,
}

impl FeatureStatus {
    /// The warning or error text.
    pub fn message(&self) -> Option<&str> {
        match self {
            Self::Warning(m) | Self::Error(m) => Some(m),
            _ => None,
        }
    }

    /// Whether the feature failed.
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }
}

/// A solid body produced by the timeline.
#[derive(Debug, Clone)]
pub struct Body {
    /// Persistent id: the feature that created the body and its index among that
    /// feature's new bodies.
    pub id: BodyId,
    /// The component the body belongs to.
    pub component: ComponentId,
    /// The B-rep, in model space: placed where the component's first occurrence puts it.
    pub solid: Solid,
    /// The persistent name of every face (see [`names`]).
    pub faces: FaceNames,
    /// Where the component's first occurrence sits in the world. `solid` is the body as
    /// the component's features built it (component space) moved by this placement.
    pub placement: Rigid3,
}

/// A triangle-mesh body (from Insert Mesh). Mesh bodies are shown, measured and
/// exported like solid bodies but take no part in modeling operations.
#[derive(Debug, Clone)]
pub struct MeshBody {
    /// Persistent id: the import feature and the mesh's index within it.
    pub id: BodyId,
    /// The component the body belongs to.
    pub component: ComponentId,
    /// The triangles, in model space (placed like [`Body::solid`]).
    pub mesh: crate::import::MeshData,
    /// Where the component's first occurrence sits in the world.
    pub placement: Rigid3,
}

/// One placed copy of a component in the assembly. The root component has one instance,
/// at index 0, with an empty path; every occurrence path below it adds one.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// The chain of occurrences from the root (empty for the root itself).
    pub path: Vec<crate::ids::OccurrenceId>,
    /// The component placed.
    pub component: ComponentId,
    /// Its placement in the world.
    pub world: Rigid3,
    /// Whether it is drawn: its occurrence and every parent occurrence are visible.
    pub visible: bool,
    /// Whether its own occurrence is grounded (the root always is).
    pub grounded: bool,
}

impl Instance {
    /// The occurrence this instance is (its last path element), or `None` for the root.
    pub fn occurrence(&self) -> Option<crate::ids::OccurrenceId> {
        self.path.last().copied()
    }
}

/// A closed region of a solved sketch, with the reference features use to name it.
#[derive(Debug, Clone)]
pub struct SketchRegion {
    /// Persistent reference to this region.
    pub reference: ProfileRef,
    /// The region in sketch coordinates.
    pub profile: SketchProfile,
}

/// A sketch after solving, in the form the UI draws and features consume.
#[derive(Debug, Clone)]
pub struct SketchGeometry {
    /// The sketch plane in model space; sketch coordinates are its local x and y.
    pub frame: Frame3,
    /// The solved sketch.
    pub sketch: Sketch,
    /// Solver entity of each document entity.
    pub entities: BTreeMap<SketchEntityId, EntityId>,
    /// Solver constraint of each document constraint, in document order (`None` if the
    /// solver rejected it).
    pub constraints: Vec<Option<ConstraintId>>,
    /// Solver constraint of each driving dimension, in document order.
    pub dimensions: Vec<Option<ConstraintId>>,
    /// What the solver reported.
    pub report: SolveReport,
    /// Constraints or dimensions the solver could not take, as messages.
    pub problems: Vec<String>,
    /// The closed regions, for extrude and revolve.
    pub regions: Vec<SketchRegion>,
}

impl SketchGeometry {
    /// The document entity of a solver entity.
    pub fn document_id(&self, id: EntityId) -> Option<SketchEntityId> {
        self.entities
            .iter()
            .find(|(_, e)| **e == id)
            .map(|(d, _)| *d)
    }

    /// A sketch point in model space.
    pub fn to_world(&self, p: Point2) -> Point3 {
        self.frame.to_world(&Point3::new(p.x, p.y, 0.0))
    }

    /// A model-space point projected into sketch coordinates.
    pub fn to_sketch(&self, p: Point3) -> Point2 {
        let d = p - self.frame.origin;
        Point2::new(d.dot(&self.frame.x), d.dot(&self.frame.y))
    }

    /// The solved position of a point entity.
    pub fn point(&self, id: SketchEntityId) -> Option<Point2> {
        self.sketch.point(*self.entities.get(&id)?)
    }

    /// Whether the solver found the entity fully constrained (Fusion draws it black).
    pub fn is_fully_constrained(&self, id: SketchEntityId) -> bool {
        self.entities
            .get(&id)
            .is_some_and(|e| self.report.is_fully_constrained(*e))
    }

    /// The region a profile reference names: the one bounded by the same curves (picking
    /// the one around the reference's seed point when several are), or failing that the
    /// region around the seed point.
    pub fn find_region(&self, reference: &ProfileRef) -> Option<&SketchRegion> {
        let seed = reference.seed_point();
        let inside = |r: &&SketchRegion| seed.is_some_and(|s| r.profile.contains(s));
        let same: Vec<&SketchRegion> = self
            .regions
            .iter()
            .filter(|r| r.reference.curves == reference.curves)
            .collect();
        match same.as_slice() {
            [one] => Some(one),
            [] => self.regions.iter().find(|r| inside(r)),
            many => many.iter().find(|r| inside(r)).or(many.first()).copied(),
        }
    }

    /// Copy the solved point positions and circle radii into `data`, so the stored
    /// sketch matches what is shown and the next solve starts from it.
    pub fn write_back(&self, data: &mut SketchData) {
        for (&id, &e) in &self.entities {
            match data.entities.get_mut(&id) {
                Some(SketchEntity::Point { position }) => {
                    if let Some(p) = self.sketch.point(e) {
                        *position = [p.x, p.y];
                    }
                }
                Some(SketchEntity::Curve {
                    curve: SketchCurve::Circle { radius, .. },
                    ..
                }) => {
                    if let Some(EntityKind::Circle { radius: r, .. }) =
                        self.sketch.entity(e).map(|x| &x.kind)
                    {
                        *radius = *r;
                    }
                }
                _ => {}
            }
        }
    }

    /// A polyline through a curve entity, in sketch coordinates (empty for points).
    pub fn curve_polyline(&self, id: SketchEntityId) -> Vec<Point2> {
        let Some(&e) = self.entities.get(&id) else {
            return Vec::new();
        };
        curve_polyline(&self.sketch, e)
    }
}

/// Sample a solver curve entity into a polyline.
pub fn curve_polyline(sketch: &Sketch, id: EntityId) -> Vec<Point2> {
    let Some((t0, t1)) = sketch.curve_domain(id) else {
        return Vec::new();
    };
    let n = match sketch.entity(id).map(|e| &e.kind) {
        Some(EntityKind::Line { .. }) => 1,
        Some(EntityKind::Spline { control_points, .. }) => 16 * control_points.len().max(2),
        _ => (((t1 - t0).abs() / TAU) * 96.0).ceil().max(8.0) as usize,
    };
    (0..=n)
        .filter_map(|i| sketch.curve_point(id, t0 + (t1 - t0) * i as f64 / n as f64))
        .collect()
}

/// Everything a regeneration produced.
#[derive(Debug, Clone, Default)]
pub struct Regeneration {
    /// The document revision this was computed from.
    pub revision: u64,
    /// Bodies in the order they were first created.
    pub bodies: Vec<Body>,
    /// Mesh bodies, in timeline order.
    pub meshes: Vec<MeshBody>,
    /// Solved sketches by feature.
    pub sketches: BTreeMap<FeatureId, SketchGeometry>,
    /// Construction planes by feature.
    pub planes: BTreeMap<FeatureId, Frame3>,
    /// Construction axes by feature.
    pub axes: BTreeMap<FeatureId, Axis>,
    /// Construction points by feature.
    pub points: BTreeMap<FeatureId, Point3>,
    /// The outcome of every timeline feature.
    pub status: BTreeMap<FeatureId, FeatureStatus>,
    /// Every placed copy of every component, depth first from the root (index 0).
    pub instances: Vec<Instance>,
    /// Every joint that computed, with its origins resolved.
    pub joints: BTreeMap<FeatureId, joints::ResolvedJoint>,
    /// Every joint origin feature's frame, in its component's space.
    pub joint_origins: BTreeMap<FeatureId, Rigid3>,
    /// Every rigid group that computed.
    pub groups: BTreeMap<FeatureId, crate::assembly::SolverGroup>,
    /// Every motion link that computed.
    pub links: BTreeMap<FeatureId, crate::assembly::SolverLink>,
    /// Every contact set that computed: the occurrence paths that may not interfere.
    pub contacts: BTreeMap<FeatureId, Vec<Vec<crate::ids::OccurrenceId>>>,
    /// Occurrences the joints moved away from their stored placement (in their parent).
    pub solved: BTreeMap<crate::ids::OccurrenceId, Rigid3>,
    /// The value of every motion of every joint, in the order of `JointType::dofs`.
    pub joint_values: BTreeMap<FeatureId, Vec<f64>>,
    /// A typical size of the design (mm), for the joint solver.
    pub assembly_scale: f64,
}

impl Body {
    fn set(&mut self, named: Named) {
        self.solid = named.solid;
        self.faces = named.names;
    }
}

impl Regeneration {
    /// A body by id.
    pub fn body(&self, id: BodyId) -> Option<&Body> {
        self.bodies.iter().find(|b| b.id == id)
    }

    /// A mesh body by id.
    pub fn mesh(&self, id: BodyId) -> Option<&MeshBody> {
        self.meshes.iter().find(|b| b.id == id)
    }

    /// The instances of `component`, with their indices into [`Regeneration::instances`].
    pub fn instances_of(&self, component: ComponentId) -> impl Iterator<Item = (usize, &Instance)> {
        self.instances
            .iter()
            .enumerate()
            .filter(move |(_, i)| i.component == component)
    }

    /// The first instance of `component` (where its bodies are placed).
    pub fn primary_instance(&self, component: ComponentId) -> Option<usize> {
        self.instances_of(component).next().map(|(i, _)| i)
    }

    /// The instance of occurrence `occ`.
    pub fn occurrence_instance(&self, occ: crate::ids::OccurrenceId) -> Option<usize> {
        self.instances
            .iter()
            .position(|i| i.occurrence() == Some(occ))
    }

    /// How instance `instance` of a body's component is placed relative to the body as
    /// stored (its component's first instance). Identity for the first instance, and for
    /// an index that is not an instance of that component.
    pub fn instance_offset(&self, component: ComponentId, instance: usize) -> Rigid3 {
        let Some(primary) = self.primary_instance(component) else {
            return Rigid3::identity();
        };
        match self.instances.get(instance) {
            Some(i) if i.component == component => {
                i.world * self.instances[primary].world.inverse()
            }
            _ => Rigid3::identity(),
        }
    }

    /// The outcome of a feature (rolled back if it was not computed).
    pub fn status(&self, id: FeatureId) -> &FeatureStatus {
        self.status.get(&id).unwrap_or(&FeatureStatus::RolledBack)
    }

    /// Features that failed, in timeline order of their ids.
    pub fn errors(&self) -> impl Iterator<Item = (FeatureId, &str)> {
        self.status.iter().filter_map(|(id, s)| match s {
            FeatureStatus::Error(m) => Some((*id, m.as_str())),
            _ => None,
        })
    }
}

/// `frame` moved by a rigid motion.
pub fn transform_frame(frame: &Frame3, xf: &Rigid3) -> Frame3 {
    Frame3::new(
        xf * frame.origin,
        xf * frame.z.into_inner(),
        xf * frame.x.into_inner(),
    )
    .unwrap_or(*frame)
}

/// The model-space frame of an origin plane. The app is Y-up like Fusion 360: XY faces
/// the front (normal +Z), XZ is the ground (normal +Y, so sketches on it extrude upward)
/// and YZ faces right (normal +X).
pub fn origin_plane_frame(plane: OriginPlane) -> Frame3 {
    let (z, x) = match plane {
        OriginPlane::XY => (Vector3::z(), Vector3::x()),
        OriginPlane::XZ => (Vector3::y(), Vector3::x()),
        OriginPlane::YZ => (Vector3::x(), -Vector3::z()),
    };
    Frame3::new(Point3::origin(), z, x).expect("origin axes are orthogonal")
}

/// The direction of an origin axis.
pub fn origin_axis_direction(axis: OriginAxis) -> Vector3 {
    match axis {
        OriginAxis::X => Vector3::x(),
        OriginAxis::Y => Vector3::y(),
        OriginAxis::Z => Vector3::z(),
    }
}

/// Convert a document sketch to a solver sketch on `frame`, with dimension values in
/// internal units (same order as `data.dimensions`, `None` where the parameter failed).
/// Returns the sketch, the entity map, the solver ids of constraints and dimensions, and
/// messages about anything that could not be converted.
#[allow(clippy::type_complexity)]
pub fn build_sketch(
    data: &SketchData,
    frame: &Frame3,
    dimensions: &[Option<f64>],
) -> (
    Sketch,
    BTreeMap<SketchEntityId, EntityId>,
    Vec<Option<ConstraintId>>,
    Vec<Option<ConstraintId>>,
    Vec<String>,
) {
    let plane = SketchPlane {
        origin: frame.origin,
        x_axis: frame.x.into_inner(),
        y_axis: frame.y.into_inner(),
    };
    let mut sketch = Sketch::new(plane);
    let mut ids = BTreeMap::new();
    let mut problems = Vec::new();
    // The fixed sketch origin.
    let origin = sketch.add_point(Point2::origin());
    let _ = sketch.set_fixed(origin, true);
    ids.insert(SketchData::ORIGIN, origin);
    // Points first: curves reference them.
    for (&id, entity) in &data.entities {
        if let SketchEntity::Point { position } = entity {
            let e = sketch.add_point(Point2::new(position[0], position[1]));
            ids.insert(id, e);
        }
    }
    for (&id, entity) in &data.entities {
        let SketchEntity::Curve {
            curve,
            construction,
        } = entity
        else {
            continue;
        };
        let map = |p: &SketchEntityId| ids.get(p).copied();
        let kind = match curve {
            SketchCurve::Line { start, end } => map(start)
                .zip(map(end))
                .map(|(start, end)| EntityKind::Line { start, end }),
            SketchCurve::Arc { center, start, end } => match (map(center), map(start), map(end)) {
                (Some(center), Some(start), Some(end)) => {
                    Some(EntityKind::Arc { center, start, end })
                }
                _ => None,
            },
            SketchCurve::Circle { center, radius } => {
                map(center).map(|center| EntityKind::Circle {
                    center,
                    radius: *radius,
                })
            }
            SketchCurve::Spline {
                control_points,
                degree,
            } => control_points
                .iter()
                .map(map)
                .collect::<Option<Vec<_>>>()
                .map(|control_points| EntityKind::Spline {
                    control_points,
                    degree: *degree,
                }),
        };
        let added = kind.ok_or_else(|| "a curve references a missing point".to_string());
        match added.and_then(|kind| {
            sketch
                .add_entity(Entity {
                    kind,
                    construction: *construction,
                    fixed: false,
                })
                .map_err(|e| e.to_string())
        }) {
            Ok(e) => {
                ids.insert(id, e);
            }
            Err(e) => problems.push(format!("curve {id}: {e}")),
        }
    }
    let mut constraint_ids = Vec::with_capacity(data.constraints.len());
    for c in &data.constraints {
        let map = |p: &SketchEntityId| ids.get(p).copied();
        let converted = match c {
            SketchConstraint::Fix(a) => {
                if let Some(a) = map(a) {
                    let _ = sketch.set_fixed(a, true);
                }
                constraint_ids.push(None);
                continue;
            }
            SketchConstraint::Coincident(a, b) => pair(map(a), map(b), Constraint::Coincident),
            SketchConstraint::Collinear(a, b) => pair(map(a), map(b), Constraint::Collinear),
            SketchConstraint::Horizontal(a) => map(a).map(Constraint::Horizontal),
            SketchConstraint::Vertical(a) => map(a).map(Constraint::Vertical),
            SketchConstraint::HorizontalPoints(a, b) => {
                pair(map(a), map(b), Constraint::HorizontalPoints)
            }
            SketchConstraint::VerticalPoints(a, b) => {
                pair(map(a), map(b), Constraint::VerticalPoints)
            }
            SketchConstraint::Parallel(a, b) => pair(map(a), map(b), Constraint::Parallel),
            SketchConstraint::Perpendicular(a, b) => {
                pair(map(a), map(b), Constraint::Perpendicular)
            }
            SketchConstraint::Tangent(a, b) => pair(map(a), map(b), Constraint::Tangent),
            SketchConstraint::Curvature(a, b) => pair(map(a), map(b), Constraint::Curvature),
            SketchConstraint::Equal(a, b) => pair(map(a), map(b), Constraint::Equal),
            SketchConstraint::Concentric(a, b) => pair(map(a), map(b), Constraint::Concentric),
            SketchConstraint::Midpoint { point, line } => map(point)
                .zip(map(line))
                .map(|(point, curve)| Constraint::Midpoint { point, curve }),
            SketchConstraint::Symmetric { a, b, line } => match (map(a), map(b), map(line)) {
                (Some(a), Some(b), Some(axis)) => Some(Constraint::Symmetric { a, b, axis }),
                _ => None,
            },
        };
        constraint_ids.push(add_constraint(&mut sketch, converted, &mut problems));
    }
    let mut dimension_ids = Vec::with_capacity(data.dimensions.len());
    for (i, d) in data.dimensions.iter().enumerate() {
        let Some(value) = dimensions.get(i).copied().flatten() else {
            problems.push(format!("dimension {} has no value", i + 1));
            dimension_ids.push(None);
            continue;
        };
        let map = |p: &SketchEntityId| ids.get(p).copied();
        let value = SketchValue::Value(value);
        let converted = match &d.kind {
            DimensionKind::Distance(a, b) => map(a)
                .zip(map(b))
                .map(|(a, b)| Constraint::Distance { a, b, value }),
            DimensionKind::Horizontal(a, b) => map(a)
                .zip(map(b))
                .map(|(a, b)| Constraint::HorizontalDistance { a, b, value }),
            DimensionKind::Vertical(a, b) => map(a)
                .zip(map(b))
                .map(|(a, b)| Constraint::VerticalDistance { a, b, value }),
            DimensionKind::Length(l) => map(l).map(|line| Constraint::Length { line, value }),
            DimensionKind::Radius(c) => map(c).map(|curve| Constraint::Radius { curve, value }),
            DimensionKind::Diameter(c) => map(c).map(|curve| Constraint::Diameter { curve, value }),
            DimensionKind::Angle(a, b) => {
                map(a)
                    .zip(map(b))
                    .map(|(a, b)| Constraint::Angle { a, b, value })
            }
        };
        dimension_ids.push(add_constraint(&mut sketch, converted, &mut problems));
    }
    (sketch, ids, constraint_ids, dimension_ids, problems)
}

fn pair(
    a: Option<EntityId>,
    b: Option<EntityId>,
    f: impl FnOnce(EntityId, EntityId) -> Constraint,
) -> Option<Constraint> {
    Some(f(a?, b?))
}

fn add_constraint(
    sketch: &mut Sketch,
    constraint: Option<Constraint>,
    problems: &mut Vec<String>,
) -> Option<ConstraintId> {
    let Some(c) = constraint else {
        problems.push("a constraint references a missing entity".into());
        return None;
    };
    let name = c.name();
    match sketch.add_constraint(c) {
        Ok(id) => Some(id),
        Err(e) => {
            problems.push(format!("{name}: {e}"));
            None
        }
    }
}

/// Solve a document sketch on `frame` and find its regions. `feature` is the sketch's
/// feature id, used in the regions' [`ProfileRef`]s.
pub fn solve_sketch(
    feature: FeatureId,
    data: &SketchData,
    frame: Frame3,
    dimensions: &[Option<f64>],
) -> SketchGeometry {
    let (mut sketch, entities, constraints, dimension_ids, problems) =
        build_sketch(data, &frame, dimensions);
    let report = Solver::default().solve(&mut sketch, &SolveRequest::default());
    let mut geometry = SketchGeometry {
        frame,
        sketch,
        entities,
        constraints,
        dimensions: dimension_ids,
        report,
        problems,
        regions: Vec::new(),
    };
    let regions = geometry
        .sketch
        .profiles()
        .into_iter()
        .map(|profile| {
            let curves = std::iter::once(&profile.outer)
                .chain(&profile.holes)
                .flat_map(|l| &l.curves)
                .filter_map(|c| geometry.document_id(c.entity))
                .collect();
            SketchRegion {
                reference: ProfileRef::new(feature, curves, interior_point(&profile)),
                profile,
            }
        })
        .collect();
    geometry.regions = regions;
    geometry
}

/// A point strictly inside a region, found on horizontal scanlines.
pub fn interior_point(profile: &SketchProfile) -> Option<Point2> {
    let loops: Vec<&ProfileLoop> = std::iter::once(&profile.outer)
        .chain(&profile.holes)
        .collect();
    let (lo, hi) = profile
        .outer
        .polyline
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p.y), hi.max(p.y))
        });
    if hi <= lo {
        return None;
    }
    // Middle first, then ever finer subdivisions, avoiding vertices exactly on the line.
    for k in [8, 4, 12, 2, 6, 10, 14, 1, 3, 5, 7, 9, 11, 13, 15] {
        let y = lo + (hi - lo) * (f64::from(k) / 16.0) + (hi - lo) * 1e-7;
        let mut xs: Vec<f64> = Vec::new();
        for l in &loops {
            let n = l.polyline.len();
            for i in 0..n {
                let (a, b) = (l.polyline[i], l.polyline[(i + 1) % n]);
                if (a.y > y) != (b.y > y) {
                    xs.push(a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        let best = xs
            .chunks_exact(2)
            .map(|w| (w[1] - w[0], (w[0] + w[1]) / 2.0))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((width, x)) = best
            && width > 1e-9
        {
            let p = Point2::new(x, y);
            if profile.contains(p) {
                return Some(p);
            }
        }
    }
    None
}

/// Kernel profile curves for one loop of a solved sketch region.
fn loop_curves(geometry: &SketchGeometry, l: &ProfileLoop) -> Result<Vec<KernelCurve>, String> {
    let sketch = &geometry.sketch;
    let mut out = Vec::new();
    for piece in &l.curves {
        let source = SourceTag(
            geometry
                .document_id(piece.entity)
                .map_or(u64::MAX, |d| u64::from(d.0)),
        );
        let entity = sketch
            .entity(piece.entity)
            .ok_or("a profile curve is missing")?;
        let at = |t: f64| {
            sketch
                .curve_point(piece.entity, t)
                .ok_or_else(|| "a profile curve is broken".to_string())
        };
        match &entity.kind {
            EntityKind::Line { .. } => {
                let (start, end) = (at(piece.start)?, at(piece.end)?);
                if (end - start).norm() > 1e-9 {
                    out.push(KernelCurve {
                        segment: ProfileSegment::Line { start, end },
                        source,
                    });
                }
            }
            EntityKind::Circle { center, radius } => {
                let c = sketch.point(*center).ok_or("a circle has no centre")?;
                out.push(arc(c, *radius, piece.start, piece.end, source)?);
            }
            EntityKind::Arc { center, start, .. } => {
                let c = sketch.point(*center).ok_or("an arc has no centre")?;
                let s = sketch.point(*start).ok_or("an arc has no start")?;
                out.push(arc(c, (s - c).norm(), piece.start, piece.end, source)?);
            }
            // Ellipses and splines become fine polylines until the kernel sweeps them
            // exactly; the faces stay planar, so booleans work on them.
            EntityKind::Ellipse { .. } | EntityKind::Spline { .. } => {
                let n = 48;
                let points: Vec<Point2> = (0..=n)
                    .map(|i| at(piece.start + (piece.end - piece.start) * f64::from(i) / 48.0))
                    .collect::<Result<_, _>>()?;
                for w in points.windows(2) {
                    if (w[1] - w[0]).norm() > 1e-9 {
                        out.push(KernelCurve {
                            segment: ProfileSegment::Line {
                                start: w[0],
                                end: w[1],
                            },
                            source,
                        });
                    }
                }
            }
            EntityKind::Point { .. } => {}
        }
    }
    Ok(out)
}

fn arc(
    center: Point2,
    radius: f64,
    t0: f64,
    t1: f64,
    source: SourceTag,
) -> Result<KernelCurve, String> {
    let circle = Circle2::new(center, radius).map_err(|e| e.to_string())?;
    Ok(KernelCurve {
        segment: ProfileSegment::Arc {
            circle,
            start_angle: t0,
            sweep: t1 - t0,
        },
        source,
    })
}

/// The kernel region for a solved sketch region.
pub fn kernel_region(geometry: &SketchGeometry, region: &SketchProfile) -> Result<Region, String> {
    Ok(Region {
        outer: loop_curves(geometry, &region.outer)?,
        holes: region
            .holes
            .iter()
            .map(|h| loop_curves(geometry, h))
            .collect::<Result<_, _>>()?,
    })
}

fn kernel_message(e: &KernelError) -> String {
    match e {
        KernelError::Unsupported(what) => format!("the kernel cannot do this yet ({what})"),
        other => other.to_string(),
    }
}

/// Run the timeline of `doc` through the sketch solver and `kernel`.
pub fn regenerate(doc: &Document, kernel: &dyn ModelingKernel) -> Regeneration {
    let instances = instances(doc);
    let mut regen = Regen {
        doc,
        kernel,
        tol: Tolerance::DEFAULT,
        recorded: BTreeMap::new(),
        component: doc.root_component(),
        out: Regeneration {
            revision: doc.revision(),
            instances,
            ..Regeneration::default()
        },
    };
    for (i, &id) in doc.timeline().iter().enumerate() {
        let Some(node) = doc.feature(id) else {
            continue;
        };
        let status = if i >= doc.marker() {
            FeatureStatus::RolledBack
        } else if node.suppressed {
            FeatureStatus::Suppressed
        } else {
            let component = node.feature.component;
            regen.component = component;
            let result = match &node.feature.kind {
                FeatureKind::Sketch(s) => regen.sketch(id, s),
                FeatureKind::Extrude(e) => regen.extrude(id, component, e),
                FeatureKind::Revolve(r) => regen.revolve(id, component, r),
                FeatureKind::ConstructionPlane(def) => regen.construction_plane(id, def),
                FeatureKind::ConstructionAxis(def) => regen.construction_axis(id, def),
                FeatureKind::ConstructionPoint(def) => regen.construction_point(id, def),
                FeatureKind::Import(import) => regen.import(id, component, import),
                FeatureKind::Fillet(f) => regen.fillet(id, f),
                FeatureKind::Chamfer(c) => regen.chamfer(id, c),
                FeatureKind::Shell(s) => regen.shell(id, s),
                FeatureKind::Draft(d) => regen.draft(id, d),
                FeatureKind::Sweep(s) => regen.sweep(id, component, s),
                FeatureKind::Loft(l) => regen.loft(id, component, l),
                FeatureKind::Hole(h) => regen.hole(id, component, h),
                FeatureKind::Thread(t) => regen.thread(t),
                FeatureKind::RectangularPattern(p) => regen.rectangular_pattern(id, component, p),
                FeatureKind::CircularPattern(p) => regen.circular_pattern(id, component, p),
                FeatureKind::Mirror(m) => regen.mirror(id, component, m),
                FeatureKind::Move(m) => regen.move_bodies(id, component, m),
                FeatureKind::Joint(j) => regen.joint(id, j),
                FeatureKind::JointOrigin(o) => regen.joint_origin(id, component, o),
                FeatureKind::RigidGroup(g) => regen.rigid_group(id, g),
                FeatureKind::MotionLink(l) => regen.motion_link(id, l),
                FeatureKind::ContactSet(c) => regen.contact_set(id, c),
                other => Err(format!("{} is not supported yet", other.type_name())),
            };
            match result {
                Ok(warnings) if warnings.is_empty() => FeatureStatus::Ok,
                Ok(warnings) => FeatureStatus::Warning(warnings.join("; ")),
                Err(e) => FeatureStatus::Error(e),
            }
        };
        regen.out.status.insert(id, status);
    }
    regen.solve_assembly();
    regen.place_bodies();
    regen.out
}

/// Every placed copy of every component, from the document's occurrence placements.
fn instances(doc: &Document) -> Vec<Instance> {
    instances_with(doc, &BTreeMap::new())
}

/// [`instances`] with some occurrences placed elsewhere (in their parent).
pub(crate) fn instances_with(
    doc: &Document,
    placements: &BTreeMap<crate::ids::OccurrenceId, Rigid3>,
) -> Vec<Instance> {
    let tree = doc.components();
    tree.flatten_with(&|o| {
        placements
            .get(&o.id)
            .copied()
            .unwrap_or_else(|| o.placement.to_isometry())
    })
    .into_iter()
    .map(|(path, component, world)| {
        let mut visible = true;
        let mut grounded = path.is_empty();
        for (i, occ) in path.iter().enumerate() {
            if let Some(o) = doc.occurrence(*occ) {
                visible &= o.visible;
                if i + 1 == path.len() {
                    grounded = o.grounded;
                }
            }
        }
        Instance {
            path,
            component,
            world,
            visible,
            grounded,
        }
    })
    .collect()
}

type Outcome = Result<Vec<String>, String>;

struct Regen<'a> {
    doc: &'a Document,
    kernel: &'a dyn ModelingKernel,
    tol: Tolerance,
    /// The component of the feature being computed.
    component: ComponentId,
    /// The tools of each feature, grouped by how they were combined, for patterns and
    /// mirrors.
    recorded: BTreeMap<FeatureId, Vec<features::Recorded>>,
    out: Regeneration,
}

impl Regen<'_> {
    fn value(&self, param: crate::ids::ParamId) -> Result<f64, String> {
        self.doc.parameter_value(param).map_err(|e| e.to_string())
    }

    fn plane(&self, r: &PlaneRef) -> Result<Frame3, String> {
        match r {
            PlaneRef::Origin { plane, component } => {
                // Another component's origin plane, seen from this feature's component.
                let to_here = self.between(*component, self.component);
                Ok(transform_frame(&origin_plane_frame(*plane), &to_here))
            }
            PlaneRef::Construction(f) => self
                .out
                .planes
                .get(f)
                .copied()
                .ok_or_else(|| "its construction plane failed".to_string()),
            PlaneRef::Face(r) => {
                let (body, face, _) = self
                    .out
                    .resolve_face(r)
                    .ok_or("its face no longer exists")?;
                let found = self.out.body(body).ok_or("its body is gone")?;
                let solid = &found.solid;
                // A face of another component's body is seen where that component sits
                // now, in this feature's component space (Fusion's in-context reference).
                let to_here = self.between(found.component, self.component);
                match solid.face_surface(face) {
                    Some(c360_topology::geom::FaceSurface::Plane(p)) => {
                        let mut frame = p.frame;
                        if to_here != Rigid3::identity() {
                            frame = transform_frame(&frame, &to_here);
                        }
                        let z = if solid.face(face).same_sense {
                            frame.z
                        } else {
                            -frame.z
                        };
                        // Keep the frame's x so sketches on the face stay put.
                        Frame3::new(frame.origin, z.into_inner(), frame.x.into_inner())
                            .ok_or_else(|| "its face has no usable frame".to_string())
                    }
                    _ => Err("its face is not planar".into()),
                }
            }
        }
    }

    fn import(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        import: &crate::import::ImportFeature,
    ) -> Outcome {
        match &import.payload {
            crate::import::ImportPayload::Mesh(mesh) => {
                mesh.validate()?;
                self.out.meshes.push(MeshBody {
                    id: BodyId {
                        feature: id,
                        index: 0,
                    },
                    component,
                    mesh: mesh.clone(),
                    placement: Rigid3::identity(),
                });
            }
            crate::import::ImportPayload::Step(step) => {
                let decoded = step.bodies()?;
                let solids = decoded.bodies.iter().map(|(_, s)| s.clone()).collect();
                self.add_bodies(id, component, names::imported(id, solids));
                return Ok(decoded.warnings.clone());
            }
        }
        Ok(Vec::new())
    }

    fn sketch(&mut self, id: FeatureId, data: &SketchData) -> Outcome {
        let frame = self.plane(&data.plane)?;
        let values: Vec<Option<f64>> = data
            .dimensions
            .iter()
            .map(|d| self.doc.parameter_value(d.param).ok())
            .collect();
        let mut warnings = Vec::new();
        let projected = self.update_projections(data, &frame, &mut warnings);
        let data = projected.as_ref().unwrap_or(data);
        let geometry = solve_sketch(id, data, frame, &values);
        warnings.extend(geometry.problems.iter().cloned());
        match geometry.report.status {
            SolveStatus::Solved => {}
            SolveStatus::OverConstrained => {
                warnings.push("the sketch is over-constrained; showing it unsolved".into());
            }
            SolveStatus::Failed => {
                warnings.push("the sketch could not be solved; showing it unsolved".into());
            }
        }
        self.out.sketches.insert(id, geometry);
        Ok(warnings)
    }

    /// The kernel profile of each referenced region, grouped per region.
    fn profiles(&self, refs: &[ProfileRef]) -> Result<(Vec<KernelProfile>, Vec<String>), String> {
        if refs.is_empty() {
            return Err("no profile is selected".into());
        }
        let mut warnings = Vec::new();
        let mut out = Vec::new();
        for r in refs {
            let name = self
                .doc
                .feature(r.sketch)
                .map_or_else(|| "its sketch".to_string(), |n| n.feature.name.clone());
            let geometry = self
                .out
                .sketches
                .get(&r.sketch)
                .ok_or_else(|| format!("{name} did not compute"))?;
            let region = geometry
                .find_region(r)
                .ok_or_else(|| format!("a profile of {name} no longer exists"))?;
            if region.reference.curves != r.curves {
                warnings.push(format!("a profile of {name} changed shape"));
            }
            out.push(KernelProfile {
                plane: geometry.frame,
                regions: vec![kernel_region(geometry, &region.profile)?],
            });
        }
        Ok((out, warnings))
    }

    fn bounds(&self, component: ComponentId) -> Aabb3 {
        self.out
            .bodies
            .iter()
            .filter(|b| b.component == component)
            .fold(Aabb3::EMPTY, |acc, b| acc.union(&b.solid.bounding_box()))
    }

    fn extrude(&mut self, id: FeatureId, component: ComponentId, e: &ExtrudeFeature) -> Outcome {
        let taper = match e.taper {
            Some(t) => self.value(t)?,
            None => 0.0,
        };
        if !taper.is_finite() {
            return Err("the taper angle is not a number".into());
        }
        let (profiles, mut warnings) = self.profiles(&e.profiles)?;
        let mut tools = Vec::new();
        for mut profile in profiles {
            let normal = profile.plane.z;
            match &e.start {
                ExtrudeStart::Profile => {}
                ExtrudeStart::Offset { distance } => {
                    profile.plane.origin += normal.into_inner() * self.value(*distance)?;
                }
                ExtrudeStart::FromObject { .. } => {
                    return Err("starting an extrude from an object is not supported yet".into());
                }
            }
            let dir = if e.flip { -normal } else { normal };
            let extent = match &e.extent {
                ExtrudeExtent::Distance { distance } => Extent::Distance {
                    dir,
                    distance: self.value(*distance)?,
                },
                ExtrudeExtent::Symmetric {
                    distance,
                    whole_length,
                } => {
                    let d = self.value(*distance)?;
                    Extent::Symmetric {
                        dir,
                        distance: if *whole_length { d } else { 2.0 * d },
                    }
                }
                ExtrudeExtent::TwoSides { first, second } => Extent::TwoSided {
                    dir,
                    forward: self.value(*first)?,
                    backward: self.value(*second)?,
                },
                ExtrudeExtent::All => {
                    let b = self.bounds(component);
                    if b.is_empty() {
                        return Err("there is no body to extrude through".into());
                    }
                    let origin = profile.plane.origin;
                    let reach = corners(&b)
                        .iter()
                        .map(|c| (c - origin).dot(&dir))
                        .fold(0.0, f64::max);
                    if reach <= self.tol.linear {
                        return Err("every body is behind the profile; try flipping".into());
                    }
                    Extent::Distance {
                        dir,
                        distance: reach + 1.0,
                    }
                }
                ExtrudeExtent::ToObject { target } => {
                    self.to_object(&profile.plane, dir, target)?
                }
            };
            if taper.abs() > 1e-12 {
                let Extent::Distance { dir, distance } = extent else {
                    return Err(
                        "a taper needs a one-sided distance or a parallel plane to stop at".into(),
                    );
                };
                tools.push(self.tapered(id, &profile, dir, distance, taper)?);
                continue;
            }
            let out = self
                .kernel
                .extrude(&profile, &extent, self.tol)
                .map_err(|e| kernel_message(&e))?;
            tools.push(names::swept(id, out.solid, &out.history));
        }
        warnings.extend(self.combine(id, component, e.operation, &e.targets, tools)?);
        Ok(warnings)
    }

    fn axis(&self, r: &AxisRef) -> Result<Axis, String> {
        let (origin, direction) = match r {
            AxisRef::Origin { axis, .. } => {
                let a = construct::origin_axis(*axis);
                (a.origin, a.direction.into_inner())
            }
            AxisRef::Construction(f) => {
                let a = self.construction_axis_of(*f)?;
                (a.origin, a.direction.into_inner())
            }
            AxisRef::SketchLine { sketch, line } => {
                let g = self
                    .out
                    .sketches
                    .get(sketch)
                    .ok_or("the sketch with the axis did not compute")?;
                let &e = g
                    .entities
                    .get(line)
                    .ok_or("the axis line no longer exists")?;
                if !matches!(
                    g.sketch.entity(e).map(|x| &x.kind),
                    Some(EntityKind::Line { .. })
                ) {
                    return Err("the axis is not a line".into());
                }
                let (Some(a), Some(b)) =
                    (g.sketch.curve_point(e, 0.0), g.sketch.curve_point(e, 1.0))
                else {
                    return Err("the axis is not a line".into());
                };
                let (a, b) = (g.to_world(a), g.to_world(b));
                (a, b - a)
            }
            AxisRef::Entity(r) => {
                let a = self.entity_axis(r)?;
                (a.origin, a.direction.into_inner())
            }
        };
        let direction = c360_core_math::UnitVector3::try_new(direction, 1e-12)
            .ok_or("the axis has no length")?;
        Ok(Axis { origin, direction })
    }

    /// Move (or copy) bodies by a rigid motion given in the feature's component space.
    fn move_bodies(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        m: &crate::feature::MoveFeature,
    ) -> Outcome {
        use crate::feature::MoveTransform;
        let motion: Rigid3 = match &m.transform {
            MoveTransform::Translate { x, y, z } => {
                Rigid3::translation(self.value(*x)?, self.value(*y)?, self.value(*z)?)
            }
            MoveTransform::Rotate { axis, angle } => {
                let a = self.axis(axis)?;
                let turn = c360_core_math::nalgebra::UnitQuaternion::from_axis_angle(
                    &a.direction,
                    self.value(*angle)?,
                );
                let o = a.origin.coords;
                Rigid3::translation(o.x, o.y, o.z)
                    * Rigid3::from_parts(Default::default(), turn)
                    * Rigid3::translation(-o.x, -o.y, -o.z)
            }
            MoveTransform::Free(p) => p.to_isometry(),
        };
        if m.bodies.is_empty() {
            return Err("there is nothing to move".into());
        }
        let mut copies: Vec<(ComponentId, Solid)> = Vec::new();
        let mut mesh_copies: Vec<(ComponentId, crate::import::MeshData)> = Vec::new();
        for b in &m.bodies {
            let solid_index = self.out.bodies.iter().position(|x| x.id == *b);
            let mesh_index = self.out.meshes.iter().position(|x| x.id == *b);
            let body_component = match (solid_index, mesh_index) {
                (Some(i), _) => self.out.bodies[i].component,
                (None, Some(i)) => self.out.meshes[i].component,
                (None, None) => return Err("a body to move no longer exists".into()),
            };
            // The motion as seen in the body's own component.
            let there = self.between(component, body_component);
            let local = there * motion * there.inverse();
            let xf = Similarity3::from_isometry(local, 1.0);
            if let Some(i) = solid_index {
                let mut solid = self.out.bodies[i].solid.clone();
                solid
                    .transform(&xf)
                    .map_err(|e| format!("the body could not be moved ({e})"))?;
                if m.copy {
                    copies.push((body_component, solid));
                } else {
                    self.out.bodies[i].solid = solid;
                }
            } else if let Some(i) = mesh_index {
                let moved: Vec<[f64; 3]> = self.out.meshes[i]
                    .mesh
                    .positions
                    .iter()
                    .map(|p| {
                        let q = local * Point3::from(*p);
                        [q.x, q.y, q.z]
                    })
                    .collect();
                let mut mesh = self.out.meshes[i].mesh.clone();
                mesh.positions = std::sync::Arc::new(moved);
                if m.copy {
                    mesh_copies.push((body_component, mesh));
                } else {
                    self.out.meshes[i].mesh = mesh;
                }
            }
        }
        // Name every copy in one pass so each face of the feature has its own name.
        let (components, solids): (Vec<ComponentId>, Vec<Solid>) = copies.into_iter().unzip();
        for (c, named) in components.into_iter().zip(names::imported(id, solids)) {
            self.add_bodies(id, c, vec![named]);
        }
        for (n, (c, mesh)) in mesh_copies.into_iter().enumerate() {
            self.out.meshes.push(MeshBody {
                id: BodyId {
                    feature: id,
                    // After any solid copies of the same feature.
                    index: 0x8000 + n as u32,
                },
                component: c,
                mesh,
                placement: Rigid3::identity(),
            });
        }
        Ok(Vec::new())
    }

    fn revolve(&mut self, id: FeatureId, component: ComponentId, r: &RevolveFeature) -> Outcome {
        let axis = self.axis(&r.axis)?;
        // (total angle, rotation applied afterwards to centre two-sided revolves)
        let (angle, back) = match &r.extent {
            RevolveExtent::Full => (TAU, 0.0),
            RevolveExtent::Angle { angle } => (self.value(*angle)?, 0.0),
            RevolveExtent::Symmetric { angle } => {
                let a = self.value(*angle)?;
                (2.0 * a, a)
            }
            RevolveExtent::TwoSides { first, second } => {
                let (a, b) = (self.value(*first)?, self.value(*second)?);
                (a + b, b)
            }
        };
        if angle.abs() < 1e-9 {
            return Err("the revolve angle is zero".into());
        }
        let (profiles, mut warnings) = self.profiles(&r.profiles)?;
        let mut tools = Vec::new();
        for profile in profiles {
            let out = self
                .kernel
                .revolve(&profile, &axis, angle.clamp(-TAU, TAU), self.tol)
                .map_err(|e| kernel_message(&e))?;
            let mut named = names::swept(id, out.solid, &out.history);
            if back != 0.0 {
                let rotation = UnitQuaternion::from_axis_angle(&axis.direction, -back);
                let xf = Similarity3::from_isometry(
                    Isometry3::rotation_wrt_point(rotation, axis.origin),
                    1.0,
                );
                // Transforms keep entity ids, so the names stay valid.
                named.solid = self
                    .kernel
                    .transform(&named.solid, &xf)
                    .map_err(|e| kernel_message(&e))?
                    .solid;
            }
            tools.push(named);
        }
        warnings.extend(self.combine(id, component, r.operation, &r.targets, tools)?);
        Ok(warnings)
    }

    /// Combine the solids a feature made with the bodies so far.
    fn combine(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        op: BodyOperation,
        targets: &[BodyId],
        tools: Vec<Named>,
    ) -> Outcome {
        // Patterns and mirrors copy these tools, but only if the feature worked.
        let kept = tools.clone();
        let warnings = self.apply_tools(id, component, op, targets, tools)?;
        self.record(id, op, targets, &kept);
        Ok(warnings)
    }

    fn apply_tools(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        op: BodyOperation,
        targets: &[BodyId],
        tools: Vec<Named>,
    ) -> Outcome {
        let mut warnings = Vec::new();
        if op == BodyOperation::NewBody {
            let merged = self.merge(id, tools);
            self.add_bodies(id, component, merged);
            return Ok(warnings);
        }
        let tool_box = tools
            .iter()
            .fold(Aabb3::EMPTY, |acc, s| acc.union(&s.solid.bounding_box()))
            .expanded(self.tol.linear);
        let hit: Vec<usize> = self
            .out
            .bodies
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                if targets.is_empty() {
                    b.component == component
                } else {
                    targets.contains(&b.id)
                }
            })
            .filter(|(_, b)| {
                // Chosen Intersect targets are all affected: one the tools miss comes
                // out empty. Otherwise only bodies the tools can reach are touched.
                (op == BodyOperation::Intersect && !targets.is_empty())
                    || b.solid.bounding_box().intersects(&tool_box)
            })
            .map(|(i, _)| i)
            .collect();
        match op {
            BodyOperation::NewBody => unreachable!("handled above"),
            BodyOperation::Join => {
                let Some((&first, rest)) = hit.split_first() else {
                    warnings.push("it touches no body, so it made a new one".into());
                    let merged = self.merge(id, tools);
                    self.add_bodies(id, component, merged);
                    return Ok(warnings);
                };
                let mut others: Vec<Named> =
                    rest.iter().map(|&i| self.out.bodies[i].named()).collect();
                others.extend(tools);
                let solids: Vec<Solid> = others.iter().map(|n| n.solid.clone()).collect();
                let joined = self
                    .kernel
                    .boolean(
                        BooleanOp::Union,
                        &self.out.bodies[first].solid,
                        &solids,
                        self.tol,
                    )
                    .map_err(|e| kernel_message(&e))?;
                let target = self.out.bodies[first].named();
                let mut inputs = vec![&target];
                inputs.extend(others.iter());
                let named = names::carried(id, joined.solid, &joined.history, &inputs, None, None);
                self.out.bodies[first].set(named);
                for &i in rest.iter().rev() {
                    self.out.bodies.remove(i);
                }
            }
            BodyOperation::Cut | BodyOperation::Intersect => {
                if hit.is_empty() {
                    return Err(format!(
                        "there is no body to {}",
                        if op == BodyOperation::Cut {
                            "cut"
                        } else {
                            "intersect"
                        }
                    ));
                }
                // Work out every result before changing any body, so a feature that
                // fails part-way contributes nothing.
                let mut results = Vec::with_capacity(hit.len());
                let solids: Vec<Solid> = tools.iter().map(|n| n.solid.clone()).collect();
                for &i in &hit {
                    let body = self.out.bodies[i].named();
                    let result = if op == BodyOperation::Cut {
                        let out = self
                            .kernel
                            .boolean(BooleanOp::Subtract, &body.solid, &solids, self.tol)
                            .map_err(|e| kernel_message(&e))?;
                        let mut inputs = vec![&body];
                        inputs.extend(tools.iter());
                        names::carried(id, out.solid, &out.history, &inputs, None, None)
                    } else {
                        self.intersect(id, &body, &tools)?
                    };
                    results.push((i, result));
                }
                let mut emptied = Vec::new();
                for (i, named) in results {
                    if named.solid.is_empty() {
                        emptied.push(i);
                    } else {
                        self.out.bodies[i].set(named);
                    }
                }
                for &i in emptied.iter().rev() {
                    self.out.bodies.remove(i);
                }
                if !emptied.is_empty() {
                    warnings.push(format!("{} body(s) were removed entirely", emptied.len()));
                }
            }
        }
        Ok(warnings)
    }

    /// The part of `body` inside any of `tools`: body ∩ (t1 ∪ t2 ∪ …). The kernel folds
    /// a tool list as body ∩ t1 ∩ t2, so each tool is intersected on its own and the
    /// pieces are joined.
    fn intersect(&self, id: FeatureId, body: &Named, tools: &[Named]) -> Result<Named, String> {
        let body_box = body.solid.bounding_box().expanded(self.tol.linear);
        let mut pieces = Vec::new();
        for tool in tools {
            if !tool.solid.bounding_box().intersects(&body_box) {
                continue;
            }
            let out = self
                .kernel
                .boolean(
                    BooleanOp::Intersect,
                    &body.solid,
                    std::slice::from_ref(&tool.solid),
                    self.tol,
                )
                .map_err(|e| kernel_message(&e))?;
            let piece = names::carried(id, out.solid, &out.history, &[body, tool], None, None);
            if !piece.solid.is_empty() {
                pieces.push(piece);
            }
        }
        let mut pieces = pieces.into_iter();
        let Some(first) = pieces.next() else {
            return Ok(Named::default());
        };
        let rest: Vec<Named> = pieces.collect();
        if rest.is_empty() {
            return Ok(first);
        }
        let solids: Vec<Solid> = rest.iter().map(|n| n.solid.clone()).collect();
        let out = self
            .kernel
            .boolean(BooleanOp::Union, &first.solid, &solids, self.tol)
            .map_err(|e| kernel_message(&e))?;
        let mut inputs = vec![&first];
        inputs.extend(rest.iter());
        Ok(names::carried(
            id,
            out.solid,
            &out.history,
            &inputs,
            None,
            None,
        ))
    }

    /// Union touching or overlapping solids so one feature makes as few bodies as
    /// possible; solids the kernel cannot union stay separate.
    fn merge(&self, id: FeatureId, solids: Vec<Named>) -> Vec<Named> {
        let mut merged: Vec<Named> = Vec::new();
        'next: for s in solids {
            let b = s.solid.bounding_box().expanded(self.tol.linear);
            for m in &mut merged {
                if m.solid.bounding_box().intersects(&b)
                    && let Ok(out) = self.kernel.boolean(
                        BooleanOp::Union,
                        &m.solid,
                        std::slice::from_ref(&s.solid),
                        self.tol,
                    )
                {
                    *m = names::carried(id, out.solid, &out.history, &[m, &s], None, None);
                    continue 'next;
                }
            }
            merged.push(s);
        }
        merged
    }

    /// The rigid motion taking component `from`'s space to component `to`'s, through the
    /// world placements of their first instances.
    fn between(&self, from: ComponentId, to: ComponentId) -> Rigid3 {
        if from == to {
            return Rigid3::identity();
        }
        let world = |c| {
            self.out
                .primary_instance(c)
                .map_or_else(Rigid3::identity, |i| self.out.instances[i].world)
        };
        world(to).inverse() * world(from)
    }

    /// Move every body from its component's space to where the component's first
    /// instance sits; drop bodies of components that are not placed anywhere.
    fn place_bodies(&mut self) {
        let world = |out: &Regeneration, c| out.primary_instance(c).map(|i| out.instances[i].world);
        let mut bodies = std::mem::take(&mut self.out.bodies);
        bodies.retain_mut(|b| {
            let Some(w) = world(&self.out, b.component) else {
                return false;
            };
            b.placement = w;
            if w != Rigid3::identity() {
                let xf = Similarity3::from_isometry(w, 1.0);
                // A rigid motion cannot fail on a valid solid; keep it unplaced if it does.
                let _ = b.solid.transform(&xf);
            }
            true
        });
        self.out.bodies = bodies;
        let mut meshes = std::mem::take(&mut self.out.meshes);
        meshes.retain_mut(|m| {
            let Some(w) = world(&self.out, m.component) else {
                return false;
            };
            m.placement = w;
            if w != Rigid3::identity() {
                let moved: Vec<[f64; 3]> = m
                    .mesh
                    .positions
                    .iter()
                    .map(|p| {
                        let q = w * Point3::from(*p);
                        [q.x, q.y, q.z]
                    })
                    .collect();
                m.mesh.positions = std::sync::Arc::new(moved);
            }
            true
        });
        self.out.meshes = meshes;
        // Sketches and construction geometry of placed components are shown where the
        // component sits too.
        let component_of = |f: &FeatureId| self.doc.feature(*f).map(|n| n.feature.component);
        let mut placements: BTreeMap<FeatureId, Rigid3> = BTreeMap::new();
        let ids = self
            .out
            .sketches
            .keys()
            .chain(self.out.planes.keys())
            .chain(self.out.axes.keys())
            .chain(self.out.points.keys());
        for f in ids {
            if let Some(w) = component_of(f).and_then(|c| world(&self.out, c))
                && w != Rigid3::identity()
            {
                placements.insert(*f, w);
            }
        }
        for (f, w) in placements {
            if let Some(g) = self.out.sketches.get_mut(&f) {
                g.frame = transform_frame(&g.frame, &w);
            }
            if let Some(p) = self.out.planes.get_mut(&f) {
                *p = transform_frame(p, &w);
            }
            if let Some(a) = self.out.axes.get_mut(&f) {
                a.origin = w * a.origin;
                a.direction =
                    c360_core_math::UnitVector3::new_normalize(w * a.direction.into_inner());
            }
            if let Some(p) = self.out.points.get_mut(&f) {
                *p = w * *p;
            }
        }
    }

    fn add_bodies(&mut self, feature: FeatureId, component: ComponentId, solids: Vec<Named>) {
        // A feature that adds bodies twice (a pattern of several features) numbers on.
        let first = self
            .out
            .bodies
            .iter()
            .filter(|b| b.id.feature == feature)
            .map(|b| b.id.index + 1)
            .max()
            .unwrap_or(0);
        for (index, named) in solids.into_iter().enumerate() {
            let id = BodyId {
                feature,
                index: first + index as u32,
            };
            // Bodies moved to another component (New Component from bodies) go there.
            let component = self
                .doc
                .data()
                .body_components
                .get(&id)
                .copied()
                .filter(|c| self.doc.components().contains(*c))
                .unwrap_or(component);
            self.out.bodies.push(Body {
                id,
                component,
                solid: named.solid,
                faces: named.names,
                placement: Rigid3::identity(),
            });
        }
    }
}

fn corners(b: &Aabb3) -> [Point3; 8] {
    let (lo, hi) = (b.min, b.max);
    std::array::from_fn(|i| {
        Point3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        )
    })
}
