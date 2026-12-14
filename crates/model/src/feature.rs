//! Feature definitions: the typed inputs of every timeline entry.
//!
//! Numeric inputs are [`ParamId`]s (every dimension in the design is a parameter, as in
//! Fusion 360), geometric inputs are persistent references ([`TopoRef`], [`PlaneRef`],
//! [`AxisRef`], [`PointRef`], [`ProfileRef`], [`BodyId`]). Nothing here holds kernel
//! handles, so a feature definition is valid across regenerations and in saved files.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::component::Placement;
use crate::ids::{BodyId, ComponentId, FeatureId, ParamId, SketchEntityId};
use crate::import::{ImportFeature, ImportPayload};
use crate::joint::{
    ContactSetFeature, JointFeature, JointOriginFeature, MotionLinkFeature, RigidGroupFeature,
};
use crate::naming::{AxisRef, PlaneRef, PointRef, TopoRef};
use crate::sketch::{ProfileRef, SketchData};
use crate::units::Dimension;

/// How a feature's new solid combines with existing bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyOperation {
    /// Create a new body.
    NewBody,
    /// Add to the target bodies.
    Join,
    /// Subtract from the target bodies.
    Cut,
    /// Keep only the overlap with the target bodies.
    Intersect,
}

/// Where an extrude starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtrudeStart {
    /// At the profile plane.
    Profile,
    /// Offset from the profile plane along the extrude direction.
    Offset {
        /// Offset distance.
        distance: ParamId,
    },
    /// From a face or plane.
    FromObject {
        /// The start plane.
        plane: PlaneRef,
    },
}

/// How far an extrude goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtrudeExtent {
    /// A distance in one direction.
    Distance {
        /// Extrusion distance.
        distance: ParamId,
    },
    /// Equal distances to both sides of the profile.
    Symmetric {
        /// Distance (per side, or total when `whole_length`).
        distance: ParamId,
        /// Whether `distance` is the total length rather than per side.
        #[serde(default)]
        whole_length: bool,
    },
    /// Different distances on each side.
    TwoSides {
        /// Distance along the direction.
        first: ParamId,
        /// Distance against the direction.
        second: ParamId,
    },
    /// Up to a face, plane or point. A point or a parallel face or plane is reached on
    /// whichever side of the profile it lies; other faces along the extrude direction.
    ToObject {
        /// The object to stop at.
        target: ExtentTarget,
    },
    /// Through every target body.
    All,
}

/// The object a "to object" extent stops at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtentTarget {
    /// A face or plane.
    Plane(PlaneRef),
    /// A vertex or point.
    Point(PointRef),
}

/// Extrude profiles or planar faces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtrudeFeature {
    /// Sketch regions to extrude.
    pub profiles: Vec<ProfileRef>,
    /// Where the extrusion starts.
    pub start: ExtrudeStart,
    /// How far it goes.
    pub extent: ExtrudeExtent,
    /// Extrude against the profile normal.
    #[serde(default)]
    pub flip: bool,
    /// Draft angle of the side faces.
    #[serde(default)]
    pub taper: Option<ParamId>,
    /// How the result combines with existing bodies.
    pub operation: BodyOperation,
    /// Bodies to combine with; empty means every body of the component.
    #[serde(default)]
    pub targets: Vec<BodyId>,
}

/// How far a revolve goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevolveExtent {
    /// A full 360° turn.
    Full,
    /// An angle in one direction.
    Angle {
        /// Revolve angle.
        angle: ParamId,
    },
    /// Equal angles to both sides.
    Symmetric {
        /// Angle per side.
        angle: ParamId,
    },
    /// Different angles to each side.
    TwoSides {
        /// Angle along the direction.
        first: ParamId,
        /// Angle against the direction.
        second: ParamId,
    },
}

/// Revolve profiles about an axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RevolveFeature {
    /// Sketch regions to revolve.
    pub profiles: Vec<ProfileRef>,
    /// Axis of revolution.
    pub axis: AxisRef,
    /// How far it turns.
    pub extent: RevolveExtent,
    /// How the result combines with existing bodies.
    pub operation: BodyOperation,
    /// Bodies to combine with; empty means every body of the component.
    #[serde(default)]
    pub targets: Vec<BodyId>,
}

/// A curve of a sketch, used as a sweep path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SketchCurveRef {
    /// The sketch feature.
    pub sketch: FeatureId,
    /// The curve entity.
    pub curve: SketchEntityId,
}

/// How a swept profile turns along its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SweepOrientation {
    /// The profile turns with the path.
    #[default]
    Perpendicular,
    /// The profile only translates.
    Parallel,
}

/// Sweep profiles along a path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SweepFeature {
    /// Sketch regions to sweep.
    pub profiles: Vec<ProfileRef>,
    /// Connected sketch curves forming the path, in any order and direction; the end
    /// nearer the profile is where the sweep starts.
    pub path: Vec<SketchCurveRef>,
    /// How the profile turns.
    #[serde(default)]
    pub orientation: SweepOrientation,
    /// How the result combines with existing bodies.
    pub operation: BodyOperation,
    /// Bodies to combine with; empty means every body of the component.
    #[serde(default)]
    pub targets: Vec<BodyId>,
}

/// Loft through sections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoftFeature {
    /// Sketch regions to pass through, in order.
    pub sections: Vec<ProfileRef>,
    /// How the result combines with existing bodies.
    pub operation: BodyOperation,
    /// Bodies to combine with; empty means every body of the component.
    #[serde(default)]
    pub targets: Vec<BodyId>,
}

/// A thread family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStandard {
    /// ISO metric profile (M6x1, ...).
    #[default]
    IsoMetric,
    /// ANSI Unified screw threads (1/4-20 UNC, ...).
    Unified,
}

/// A thread size from [`crate::threads`], as recorded on tapped holes and threads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadSpec {
    /// The thread family.
    pub standard: ThreadStandard,
    /// The designation in that family's table, e.g. `"M6x1"` or `"1/4-20 UNC"`.
    pub designation: String,
    /// Tolerance class, e.g. `"6H"` (internal) or `"6g"` (external).
    #[serde(default)]
    pub class: String,
    /// Model the thread geometry instead of only recording it.
    #[serde(default)]
    pub modeled: bool,
}

/// Thread a cylindrical face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadFeature {
    /// The cylindrical faces to thread.
    pub faces: Vec<TopoRef>,
    /// Thread size.
    pub spec: ThreadSpec,
    /// Thread the whole face.
    #[serde(default = "yes")]
    pub full_length: bool,
    /// Thread length when not the full face.
    #[serde(default)]
    pub length: Option<ParamId>,
}

/// Round edges with a constant radius.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilletFeature {
    /// Edges to round.
    pub edges: Vec<TopoRef>,
    /// Fillet radius.
    pub radius: ParamId,
    /// Also round edges tangent-continuous with the selection.
    #[serde(default = "yes")]
    pub tangent_chain: bool,
}

fn yes() -> bool {
    true
}

/// The sizing of a chamfer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChamferKind {
    /// Equal setback on both faces.
    EqualDistance {
        /// Setback.
        distance: ParamId,
    },
    /// A different setback on each face.
    TwoDistances {
        /// Setback on the first face.
        first: ParamId,
        /// Setback on the second face.
        second: ParamId,
    },
    /// A setback and an angle.
    DistanceAngle {
        /// Setback.
        distance: ParamId,
        /// Angle from the first face.
        angle: ParamId,
    },
}

/// Bevel edges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChamferFeature {
    /// Edges to bevel.
    pub edges: Vec<TopoRef>,
    /// Chamfer sizing.
    pub kind: ChamferKind,
    /// Also bevel edges tangent-continuous with the selection.
    #[serde(default = "yes")]
    pub tangent_chain: bool,
}

/// Hollow out bodies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellFeature {
    /// Faces to remove (open the shell); may be empty for a closed hollow body.
    pub faces: Vec<TopoRef>,
    /// Bodies to shell when no faces are removed.
    #[serde(default)]
    pub bodies: Vec<BodyId>,
    /// Wall thickness inward.
    pub inside_thickness: ParamId,
    /// Wall thickness outward.
    #[serde(default)]
    pub outside_thickness: Option<ParamId>,
}

/// Tilt faces so the part can be pulled out of a mold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DraftFeature {
    /// Faces to tilt.
    pub faces: Vec<TopoRef>,
    /// The neutral plane: faces keep their size where they cross it, and the part is
    /// pulled along its normal.
    pub plane: PlaneRef,
    /// Draft angle.
    pub angle: ParamId,
    /// Pull against the plane's normal instead.
    #[serde(default)]
    pub flip: bool,
}

/// Hole profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleKind {
    /// A plain drilled hole.
    Simple,
    /// A stepped counterbore.
    Counterbore {
        /// Counterbore diameter.
        diameter: ParamId,
        /// Counterbore depth.
        depth: ParamId,
    },
    /// A conical countersink.
    Countersink {
        /// Countersink diameter.
        diameter: ParamId,
        /// Included countersink angle.
        angle: ParamId,
    },
}

/// How deep a hole goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleExtent {
    /// A fixed depth.
    Distance {
        /// Depth.
        depth: ParamId,
    },
    /// Through every target body.
    ThroughAll,
    /// Up to a face or plane.
    ToObject {
        /// Where the hole stops.
        plane: PlaneRef,
    },
}

/// Drill holes at points on a face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HoleFeature {
    /// The face or plane the holes start from.
    pub face: PlaneRef,
    /// Hole centres (usually sketch points).
    pub positions: Vec<PointRef>,
    /// Hole profile.
    pub kind: HoleKind,
    /// Bore diameter.
    pub diameter: ParamId,
    /// Bore depth.
    pub extent: HoleExtent,
    /// Drill-point included angle (180° for a flat bottom).
    pub tip_angle: ParamId,
    /// Bodies to cut; empty means every body of the component.
    #[serde(default)]
    pub targets: Vec<BodyId>,
    /// Thread data of a tapped hole (the bore is then the tap drill).
    #[serde(default)]
    pub tap: Option<ThreadSpec>,
    /// Drill along the plane's normal instead of against it.
    #[serde(default)]
    pub flip: bool,
}

/// What a pattern or mirror copies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternTarget {
    /// Whole bodies.
    Bodies(Vec<BodyId>),
    /// Faces (the kernel rebuilds them as a feature on the same body).
    Faces(Vec<TopoRef>),
    /// The faces created by earlier features.
    Features(Vec<FeatureId>),
}

/// One direction of a rectangular pattern.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternDirection {
    /// Direction of travel.
    pub axis: AxisRef,
    /// Number of instances including the original (on each side when symmetric).
    pub count: ParamId,
    /// Distance between neighbouring instances.
    pub spacing: ParamId,
    /// Copy to both sides of the original: `count` instances each way, sharing the
    /// original (`2 × count − 1` in all).
    #[serde(default)]
    pub symmetric: bool,
}

/// Copy geometry along one or two directions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RectangularPatternFeature {
    /// What to copy.
    pub target: PatternTarget,
    /// First direction.
    pub first: PatternDirection,
    /// Optional second direction.
    #[serde(default)]
    pub second: Option<PatternDirection>,
}

/// Copy geometry around an axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CircularPatternFeature {
    /// What to copy.
    pub target: PatternTarget,
    /// Axis of rotation.
    pub axis: AxisRef,
    /// Number of instances including the original (on each side when symmetric).
    pub count: ParamId,
    /// Total angle spanned (on each side when symmetric); a full turn spaces the
    /// instances evenly around it.
    pub angle: ParamId,
    /// Copy to both sides of the original: `count` instances over `angle` each way,
    /// sharing the original (ignored for a full turn).
    #[serde(default)]
    pub symmetric: bool,
}

/// Mirror geometry about a plane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MirrorFeature {
    /// What to mirror.
    pub target: PatternTarget,
    /// Mirror plane.
    pub plane: PlaneRef,
}

/// Boolean between existing bodies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CombineFeature {
    /// The body that receives the result.
    pub target: BodyId,
    /// Bodies combined into the target.
    pub tools: Vec<BodyId>,
    /// Join, cut or intersect (`NewBody` is invalid here).
    pub operation: BodyOperation,
    /// Keep the tool bodies after combining.
    #[serde(default)]
    pub keep_tools: bool,
}

/// How a move feature transforms bodies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveTransform {
    /// Translate by a vector.
    Translate {
        /// X distance.
        x: ParamId,
        /// Y distance.
        y: ParamId,
        /// Z distance.
        z: ParamId,
    },
    /// Rotate about an axis.
    Rotate {
        /// Rotation axis.
        axis: AxisRef,
        /// Rotation angle.
        angle: ParamId,
    },
    /// An arbitrary rigid placement (from a free drag).
    Free(Placement),
}

/// Move or copy bodies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveFeature {
    /// Bodies to move.
    pub bodies: Vec<BodyId>,
    /// The transform.
    pub transform: MoveTransform,
    /// Leave the originals in place and move copies instead.
    #[serde(default)]
    pub copy: bool,
}

/// How a construction plane is defined.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaneDefinition {
    /// Parallel to a plane at a distance.
    Offset {
        /// Base plane.
        plane: PlaneRef,
        /// Offset along its normal.
        distance: ParamId,
    },
    /// Through an axis at an angle to a plane.
    AtAngle {
        /// Base plane.
        plane: PlaneRef,
        /// Hinge axis lying in the base plane.
        axis: AxisRef,
        /// Angle from the base plane.
        angle: ParamId,
    },
    /// Halfway between two planes.
    Midplane {
        /// First plane.
        a: PlaneRef,
        /// Second plane.
        b: PlaneRef,
    },
    /// Through three points.
    ThreePoints {
        /// First point (becomes the plane origin).
        a: PointRef,
        /// Second point.
        b: PointRef,
        /// Third point.
        c: PointRef,
    },
    /// Perpendicular to an axis through a point.
    NormalToAxis {
        /// The plane normal.
        axis: AxisRef,
        /// A point on the plane.
        point: PointRef,
    },
}

/// How a construction axis is defined.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisDefinition {
    /// Through two points.
    TwoPoints {
        /// Start.
        a: PointRef,
        /// End.
        b: PointRef,
    },
    /// The intersection line of two planes.
    TwoPlanes {
        /// First plane.
        a: PlaneRef,
        /// Second plane.
        b: PlaneRef,
    },
    /// Along an existing edge or axis.
    Along(AxisRef),
    /// Perpendicular to a plane through a point.
    NormalToPlane {
        /// The plane.
        plane: PlaneRef,
        /// A point the axis passes through.
        point: PointRef,
    },
}

/// How a construction point is defined.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointDefinition {
    /// At an existing vertex or point.
    At(PointRef),
    /// Where three planes meet.
    ThreePlanes {
        /// First plane.
        a: PlaneRef,
        /// Second plane.
        b: PlaneRef,
        /// Third plane.
        c: PlaneRef,
    },
    /// Where an axis pierces a plane.
    AxisPlane {
        /// The axis.
        axis: AxisRef,
        /// The plane.
        plane: PlaneRef,
    },
}

/// What a timeline entry does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum FeatureKind {
    /// A 2D sketch.
    Sketch(SketchData),
    /// Extrude.
    Extrude(ExtrudeFeature),
    /// Revolve.
    Revolve(RevolveFeature),
    /// Sweep.
    Sweep(SweepFeature),
    /// Loft.
    Loft(LoftFeature),
    /// Thread.
    Thread(ThreadFeature),
    /// Fillet.
    Fillet(FilletFeature),
    /// Chamfer.
    Chamfer(ChamferFeature),
    /// Shell.
    Shell(ShellFeature),
    /// Draft.
    Draft(DraftFeature),
    /// Hole.
    Hole(HoleFeature),
    /// Rectangular pattern.
    RectangularPattern(RectangularPatternFeature),
    /// Circular pattern.
    CircularPattern(CircularPatternFeature),
    /// Mirror.
    Mirror(MirrorFeature),
    /// Combine.
    Combine(CombineFeature),
    /// Move / copy.
    Move(MoveFeature),
    /// Construction plane.
    ConstructionPlane(PlaneDefinition),
    /// Construction axis.
    ConstructionAxis(AxisDefinition),
    /// Construction point.
    ConstructionPoint(PointDefinition),
    /// Geometry read from another file (Insert Mesh).
    Import(ImportFeature),
    /// A joint between two components.
    Joint(JointFeature),
    /// A named joint origin in a component.
    JointOrigin(JointOriginFeature),
    /// Components that move as one.
    RigidGroup(RigidGroupFeature),
    /// Two joint motions coupled at a ratio.
    MotionLink(MotionLinkFeature),
    /// Components that may not pass through each other.
    ContactSet(ContactSetFeature),
}

impl FeatureKind {
    /// The base of the default name ("Extrude" → "Extrude1").
    pub fn type_name(&self) -> &'static str {
        match self {
            FeatureKind::Sketch(_) => "Sketch",
            FeatureKind::Extrude(_) => "Extrude",
            FeatureKind::Revolve(_) => "Revolve",
            FeatureKind::Sweep(_) => "Sweep",
            FeatureKind::Loft(_) => "Loft",
            FeatureKind::Thread(_) => "Thread",
            FeatureKind::Fillet(_) => "Fillet",
            FeatureKind::Chamfer(_) => "Chamfer",
            FeatureKind::Shell(_) => "Shell",
            FeatureKind::Draft(_) => "Draft",
            FeatureKind::Hole(_) => "Hole",
            FeatureKind::RectangularPattern(_) => "RectangularPattern",
            FeatureKind::CircularPattern(_) => "CircularPattern",
            FeatureKind::Mirror(_) => "Mirror",
            FeatureKind::Combine(_) => "Combine",
            FeatureKind::Move(_) => "Move",
            FeatureKind::ConstructionPlane(_) => "Plane",
            FeatureKind::ConstructionAxis(_) => "Axis",
            FeatureKind::ConstructionPoint(_) => "Point",
            FeatureKind::Import(i) => match i.payload {
                ImportPayload::Mesh(_) => "Mesh",
                ImportPayload::Step(_) => "STEP",
            },
            FeatureKind::Joint(j) if j.as_built => "AsBuiltJoint",
            FeatureKind::Joint(_) => "Joint",
            FeatureKind::JointOrigin(_) => "JointOrigin",
            FeatureKind::RigidGroup(_) => "RigidGroup",
            FeatureKind::MotionLink(_) => "MotionLink",
            FeatureKind::ContactSet(_) => "ContactSet",
        }
    }
}

/// A timeline entry: a named feature in a component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    /// Display name, unique within the design.
    pub name: String,
    /// The component the feature belongs to.
    pub component: ComponentId,
    /// What it does.
    pub kind: FeatureKind,
}

/// A parameter slot of a feature together with the dimension it must have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamSlot {
    /// The parameter.
    pub param: ParamId,
    /// The dimension the feature needs.
    pub dimension: Dimension,
}

#[derive(Default)]
struct Collector {
    params: Vec<ParamSlot>,
    features: BTreeSet<FeatureId>,
}

impl Collector {
    fn param(&mut self, param: ParamId, dimension: Dimension) {
        self.params.push(ParamSlot { param, dimension });
    }
    fn length(&mut self, p: ParamId) {
        self.param(p, Dimension::LENGTH);
    }
    fn angle(&mut self, p: ParamId) {
        self.param(p, Dimension::ANGLE);
    }
    fn count(&mut self, p: ParamId) {
        self.param(p, Dimension::SCALAR);
    }
    fn plane(&mut self, r: &PlaneRef) {
        self.features.extend(r.features());
    }
    fn axis(&mut self, r: &AxisRef) {
        self.features.extend(r.features());
    }
    fn point(&mut self, r: &PointRef) {
        self.features.extend(r.features());
    }
    fn topo(&mut self, r: &TopoRef) {
        self.features.extend(r.features());
    }
    fn body(&mut self, b: &BodyId) {
        self.features.insert(b.feature);
    }
    fn bodies(&mut self, bs: &[BodyId]) {
        bs.iter().for_each(|b| self.body(b));
    }
    fn profiles(&mut self, ps: &[ProfileRef]) {
        self.features.extend(ps.iter().map(|p| p.sketch));
    }
    fn pattern_target(&mut self, t: &PatternTarget) {
        match t {
            PatternTarget::Bodies(bs) => self.bodies(bs),
            PatternTarget::Faces(fs) => fs.iter().for_each(|f| self.topo(f)),
            PatternTarget::Features(fs) => self.features.extend(fs.iter().copied()),
        }
    }
    fn direction(&mut self, d: &PatternDirection) {
        self.axis(&d.axis);
        self.count(d.count);
        self.length(d.spacing);
    }
}

impl Feature {
    fn collect(&self) -> Collector {
        let mut c = Collector::default();
        match &self.kind {
            FeatureKind::Sketch(s) => {
                c.plane(&s.plane);
                for p in &s.projections {
                    c.topo(&p.edge);
                }
                for d in &s.dimensions {
                    let dim = match d.kind {
                        crate::sketch::DimensionKind::Angle(..) => Dimension::ANGLE,
                        _ => Dimension::LENGTH,
                    };
                    c.param(d.param, dim);
                }
            }
            FeatureKind::Extrude(e) => {
                c.profiles(&e.profiles);
                match &e.start {
                    ExtrudeStart::Profile => {}
                    ExtrudeStart::Offset { distance } => c.length(*distance),
                    ExtrudeStart::FromObject { plane } => c.plane(plane),
                }
                match &e.extent {
                    ExtrudeExtent::Distance { distance }
                    | ExtrudeExtent::Symmetric { distance, .. } => c.length(*distance),
                    ExtrudeExtent::TwoSides { first, second } => {
                        c.length(*first);
                        c.length(*second);
                    }
                    ExtrudeExtent::ToObject { target } => match target {
                        ExtentTarget::Plane(p) => c.plane(p),
                        ExtentTarget::Point(p) => c.point(p),
                    },
                    ExtrudeExtent::All => {}
                }
                if let Some(t) = e.taper {
                    c.angle(t);
                }
                c.bodies(&e.targets);
            }
            FeatureKind::Revolve(r) => {
                c.profiles(&r.profiles);
                c.axis(&r.axis);
                match &r.extent {
                    RevolveExtent::Full => {}
                    RevolveExtent::Angle { angle } | RevolveExtent::Symmetric { angle } => {
                        c.angle(*angle);
                    }
                    RevolveExtent::TwoSides { first, second } => {
                        c.angle(*first);
                        c.angle(*second);
                    }
                }
                c.bodies(&r.targets);
            }
            FeatureKind::Sweep(s) => {
                c.profiles(&s.profiles);
                c.features.extend(s.path.iter().map(|p| p.sketch));
                c.bodies(&s.targets);
            }
            FeatureKind::Loft(l) => {
                c.profiles(&l.sections);
                c.bodies(&l.targets);
            }
            FeatureKind::Thread(t) => {
                t.faces.iter().for_each(|f| c.topo(f));
                if let Some(l) = t.length {
                    c.length(l);
                }
            }
            FeatureKind::Fillet(f) => {
                f.edges.iter().for_each(|e| c.topo(e));
                c.length(f.radius);
            }
            FeatureKind::Chamfer(ch) => {
                ch.edges.iter().for_each(|e| c.topo(e));
                match &ch.kind {
                    ChamferKind::EqualDistance { distance } => c.length(*distance),
                    ChamferKind::TwoDistances { first, second } => {
                        c.length(*first);
                        c.length(*second);
                    }
                    ChamferKind::DistanceAngle { distance, angle } => {
                        c.length(*distance);
                        c.angle(*angle);
                    }
                }
            }
            FeatureKind::Shell(s) => {
                s.faces.iter().for_each(|f| c.topo(f));
                c.bodies(&s.bodies);
                c.length(s.inside_thickness);
                if let Some(o) = s.outside_thickness {
                    c.length(o);
                }
            }
            FeatureKind::Draft(d) => {
                d.faces.iter().for_each(|f| c.topo(f));
                c.plane(&d.plane);
                c.angle(d.angle);
            }
            FeatureKind::Hole(h) => {
                c.plane(&h.face);
                h.positions.iter().for_each(|p| c.point(p));
                match &h.kind {
                    HoleKind::Simple => {}
                    HoleKind::Counterbore { diameter, depth } => {
                        c.length(*diameter);
                        c.length(*depth);
                    }
                    HoleKind::Countersink { diameter, angle } => {
                        c.length(*diameter);
                        c.angle(*angle);
                    }
                }
                c.length(h.diameter);
                match &h.extent {
                    HoleExtent::Distance { depth } => c.length(*depth),
                    HoleExtent::ThroughAll => {}
                    HoleExtent::ToObject { plane } => c.plane(plane),
                }
                c.angle(h.tip_angle);
                c.bodies(&h.targets);
            }
            FeatureKind::RectangularPattern(p) => {
                c.pattern_target(&p.target);
                c.direction(&p.first);
                if let Some(d) = &p.second {
                    c.direction(d);
                }
            }
            FeatureKind::CircularPattern(p) => {
                c.pattern_target(&p.target);
                c.axis(&p.axis);
                c.count(p.count);
                c.angle(p.angle);
            }
            FeatureKind::Mirror(m) => {
                c.pattern_target(&m.target);
                c.plane(&m.plane);
            }
            FeatureKind::Combine(cb) => {
                c.body(&cb.target);
                c.bodies(&cb.tools);
            }
            FeatureKind::Move(m) => {
                c.bodies(&m.bodies);
                match &m.transform {
                    MoveTransform::Translate { x, y, z } => {
                        c.length(*x);
                        c.length(*y);
                        c.length(*z);
                    }
                    MoveTransform::Rotate { axis, angle } => {
                        c.axis(axis);
                        c.angle(*angle);
                    }
                    MoveTransform::Free(_) => {}
                }
            }
            FeatureKind::ConstructionPlane(def) => match def {
                PlaneDefinition::Offset { plane, distance } => {
                    c.plane(plane);
                    c.length(*distance);
                }
                PlaneDefinition::AtAngle { plane, axis, angle } => {
                    c.plane(plane);
                    c.axis(axis);
                    c.angle(*angle);
                }
                PlaneDefinition::Midplane { a, b } => {
                    c.plane(a);
                    c.plane(b);
                }
                PlaneDefinition::ThreePoints { a, b, c: p } => {
                    c.point(a);
                    c.point(b);
                    c.point(p);
                }
                PlaneDefinition::NormalToAxis { axis, point } => {
                    c.axis(axis);
                    c.point(point);
                }
            },
            FeatureKind::ConstructionAxis(def) => match def {
                AxisDefinition::TwoPoints { a, b } => {
                    c.point(a);
                    c.point(b);
                }
                AxisDefinition::TwoPlanes { a, b } => {
                    c.plane(a);
                    c.plane(b);
                }
                AxisDefinition::Along(a) => c.axis(a),
                AxisDefinition::NormalToPlane { plane, point } => {
                    c.plane(plane);
                    c.point(point);
                }
            },
            FeatureKind::ConstructionPoint(def) => match def {
                PointDefinition::At(p) => c.point(p),
                PointDefinition::ThreePlanes { a, b, c: p } => {
                    c.plane(a);
                    c.plane(b);
                    c.plane(p);
                }
                PointDefinition::AxisPlane { axis, plane } => {
                    c.axis(axis);
                    c.plane(plane);
                }
            },
            FeatureKind::Import(_) => {}
            FeatureKind::Joint(j) => {
                c.features.extend(j.one.geometry.features());
                c.features.extend(j.two.geometry.features());
                if let Some(a) = j.angle {
                    c.angle(a);
                }
                if let Some(o) = j.offset {
                    c.length(o);
                }
            }
            FeatureKind::JointOrigin(o) => {
                c.features.extend(o.geometry.features());
                if let Some(a) = o.angle {
                    c.angle(a);
                }
                if let Some(off) = o.offset {
                    c.length(off);
                }
            }
            FeatureKind::RigidGroup(_) | FeatureKind::ContactSet(_) => {}
            FeatureKind::MotionLink(l) => {
                c.features.insert(l.first.joint);
                c.features.insert(l.second.joint);
            }
        }
        c
    }

    /// Every parameter the feature reads, with the dimension it requires.
    pub fn parameter_slots(&self) -> Vec<ParamSlot> {
        self.collect().params
    }

    /// Every parameter the feature reads.
    pub fn parameters(&self) -> Vec<ParamId> {
        self.collect().params.into_iter().map(|s| s.param).collect()
    }

    /// Every earlier feature whose output this feature consumes. A feature must stay after
    /// all of these in the timeline.
    pub fn dependencies(&self) -> BTreeSet<FeatureId> {
        self.collect().features
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::SketchEntityId;
    use crate::naming::{EntityKey, FaceKey, FaceRole, Fingerprint, GeneratedRole};

    #[test]
    fn extrude_reports_params_and_dependencies() {
        let f = Feature {
            name: "Extrude1".into(),
            component: ComponentId(1),
            kind: FeatureKind::Extrude(ExtrudeFeature {
                profiles: vec![ProfileRef {
                    sketch: FeatureId(10),
                    curves: vec![SketchEntityId(1)],
                    seed: None,
                }],
                start: ExtrudeStart::FromObject {
                    plane: PlaneRef::Face(TopoRef {
                        key: EntityKey::Face(FaceKey {
                            feature: FeatureId(7),
                            role: FaceRole::Generated(GeneratedRole::EndCap),
                        }),
                        fingerprint: Fingerprint::default(),
                    }),
                },
                extent: ExtrudeExtent::TwoSides {
                    first: ParamId(20),
                    second: ParamId(21),
                },
                flip: false,
                taper: Some(ParamId(22)),
                operation: BodyOperation::Join,
                targets: vec![BodyId {
                    feature: FeatureId(3),
                    index: 0,
                }],
            }),
        };
        assert_eq!(
            f.parameter_slots(),
            vec![
                ParamSlot {
                    param: ParamId(20),
                    dimension: Dimension::LENGTH
                },
                ParamSlot {
                    param: ParamId(21),
                    dimension: Dimension::LENGTH
                },
                ParamSlot {
                    param: ParamId(22),
                    dimension: Dimension::ANGLE
                },
            ]
        );
        let deps: Vec<u64> = f.dependencies().into_iter().map(|f| f.0).collect();
        assert_eq!(deps, [3, 7, 10]);
    }
}
