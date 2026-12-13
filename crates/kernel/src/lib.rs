//! Kernel: solid modeling operations.
//!
//! Extrude, revolve, sweep, loft, boolean union/subtract/intersect, fillet, chamfer, shell
//! and draft. Everything above this crate talks to the kernel only through the
//! [`ModelingKernel`] trait, so the implementation can be swapped (our own Rust kernel,
//! or a binding to an external kernel for comparison testing) without touching `model`,
//! `io` or the UI. See `docs/adr/0001-geometry-kernel.md`.
//!
//! The kernel also tessellates B-rep bodies into `f64` triangle meshes ([`tessellate`]).
//! Both `io` (STL/3MF export) and `render` consume those meshes, so tessellation must live
//! below them.
//!
//! # API direction
//!
//! - Operations are pure: they take input solids and parameters and return a new
//!   [`Solid`] or a [`KernelError`]; they never mutate the document.
//! - Each operation returns a [`ShapeHistory`] saying which output faces/edges came from
//!   which inputs, so `model` can maintain persistent names across recomputes.
//! - Tolerances come from `c360_core_math::Tolerance` and are passed explicitly.

mod blend;
mod boolean;
mod loft;
mod mass;
mod mirror;
mod primitives;
mod profile;
mod rebuild;
mod rust_kernel;
mod shell;
mod sweep;
mod sweep_path;
mod tessellate;
mod tweak;
mod up_to;

pub use blend::is_smooth as is_smooth_edge;
use c360_core_math::{Frame3, Point3, Similarity3, Tolerance, UnitVector3};
use c360_topology::{EdgeId, FaceId};
pub use c360_topology::{EntityRef, Solid, ValidityIssue};

pub use mass::{MassProperties, mass_properties_of_mesh};
pub use profile::{Profile, ProfileCurve, ProfileSegment, Region};
pub use rust_kernel::RustKernel;
pub use sweep_path::{PathSegment, SweepOrientation, SweepPath};
pub use tessellate::{BodyMesh, EdgePolyline, FaceMesh, TessellationParams, tessellate};

/// Errors a modeling operation can return.
#[derive(Debug, Clone, thiserror::Error, PartialEq)]
pub enum KernelError {
    /// The operation is not implemented by this kernel yet.
    #[error("operation not supported by this kernel: {0}")]
    Unsupported(&'static str),
    /// Inputs were geometrically invalid (self-intersecting profile, zero distance, ...).
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// The algorithm ran and failed; `stage` names where (e.g. "intersect", "classify").
    #[error("{op} failed during {stage}: {reason}")]
    Failed {
        /// Operation name.
        op: &'static str,
        /// Algorithm stage.
        stage: &'static str,
        /// What went wrong.
        reason: String,
        /// Where, if known.
        at: Option<Point3>,
    },
    /// The operation produced a solid that fails validation.
    #[error("result is invalid: {0:?}")]
    InvalidResult(Vec<ValidityIssue>),
}

impl From<c360_topology::TopologyError> for KernelError {
    fn from(e: c360_topology::TopologyError) -> Self {
        Self::Failed {
            op: "build",
            stage: "topology",
            reason: e.to_string(),
            at: None,
        }
    }
}

/// Boolean operation kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BooleanOp {
    /// Target ∪ tools ("join").
    Union,
    /// Target − tools ("cut").
    Subtract,
    /// Target ∩ tools.
    Intersect,
}

/// A stable identifier of the input (typically a sketch curve) that a profile curve came
/// from; echoed back in [`ShapeHistory`] so `model` can name generated faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct SourceTag(pub u64);

/// An entity of one of an operation's input solids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InputRef {
    /// Which operand: 0 is the target, 1.. are tools.
    pub operand: u16,
    /// The entity within that operand.
    pub entity: EntityRef,
}

/// What a newly generated output entity was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// An entity of an input solid (e.g. an intersection edge between two input faces
    /// records both faces).
    Input(InputRef),
    /// The lateral face swept by a profile curve, or the edge swept by a profile vertex
    /// when `source` names the curve that starts at that vertex.
    Profile {
        /// The profile curve.
        source: SourceTag,
    },
    /// The edge swept by the start vertex of a profile curve (lateral edge of an extrude,
    /// parallel circle of a revolve).
    ProfileVertex {
        /// The profile curve starting at the vertex.
        source: SourceTag,
    },
    /// The copy of a profile curve bounding a start or end cap.
    ProfileCapEdge {
        /// The profile curve.
        source: SourceTag,
        /// `true` at the start cap.
        start: bool,
    },
    /// A start or end cap face.
    Cap {
        /// `true` for the start cap.
        start: bool,
    },
    /// A named part of a primitive, e.g. `"top"` or `"side"`.
    Primitive {
        /// The role name; stable across versions.
        role: &'static str,
    },
}

/// Where every entity of an operation's output came from. `c360-model` turns this into
/// persistent names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShapeHistory {
    /// Same entity, possibly trimmed or moved: input → output.
    pub modified: Vec<(InputRef, EntityRef)>,
    /// New entities and what they were made from.
    pub generated: Vec<(Origin, EntityRef)>,
    /// Input entities that no longer exist.
    pub deleted: Vec<InputRef>,
}

impl ShapeHistory {
    /// Output entities generated from `origin`.
    pub fn generated_from(&self, origin: Origin) -> impl Iterator<Item = EntityRef> + '_ {
        self.generated
            .iter()
            .filter(move |(o, _)| *o == origin)
            .map(|(_, e)| *e)
    }

    /// Output entities that `input` became.
    pub fn modified_from(&self, input: InputRef) -> impl Iterator<Item = EntityRef> + '_ {
        self.modified
            .iter()
            .filter(move |(i, _)| *i == input)
            .map(|(_, e)| *e)
    }
}

/// Something the operation did that the user may want to know about but that did not
/// stop it.
#[derive(Debug, Clone, PartialEq)]
pub enum KernelWarning {
    /// A tolerance was grown on an entity.
    ToleranceGrown {
        /// The entity.
        entity: EntityRef,
        /// The new tolerance.
        tolerance: f64,
    },
    /// Any other note.
    Note(String),
}

/// The result of a successful operation.
#[derive(Debug, Clone)]
pub struct OpOutput {
    /// The new solid.
    pub solid: Solid,
    /// Where its entities came from.
    pub history: ShapeHistory,
    /// Non-fatal notes.
    pub warnings: Vec<KernelWarning>,
}

/// Result of a modeling operation.
pub type OpResult = Result<OpOutput, KernelError>;

/// How far to extrude, along a unit direction.
#[derive(Debug, Clone)]
pub enum Extent {
    /// From the profile plane to `distance` along `dir` (negative goes backwards).
    Distance {
        /// Direction; need not be the plane normal, but must not lie in the plane.
        dir: UnitVector3,
        /// Signed distance.
        distance: f64,
    },
    /// `distance / 2` to each side of the profile plane.
    Symmetric {
        /// Direction.
        dir: UnitVector3,
        /// Total distance.
        distance: f64,
    },
    /// `forward` along `dir` and `backward` against it.
    TwoSided {
        /// Direction.
        dir: UnitVector3,
        /// Distance along `dir`.
        forward: f64,
        /// Distance against `dir`.
        backward: f64,
    },
    /// Up to a face of a body: the extrusion stops where it meets the face's surface
    /// (extended past the face's edges). Every part of the profile must reach it.
    UpToFace {
        /// Direction.
        dir: UnitVector3,
        /// Body containing the face.
        body: Box<Solid>,
        /// The face.
        face: FaceId,
    },
}

/// An axis of revolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    /// A point on the axis.
    pub origin: Point3,
    /// Direction; positive angles turn right-handed about it.
    pub direction: UnitVector3,
}

/// A primitive solid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Primitive {
    /// A box with one corner at `frame.origin`, extending `size` along the frame's axes.
    Box {
        /// Placement.
        frame: Frame3,
        /// Extents along x, y and z (all positive).
        size: c360_core_math::Vector3,
    },
    /// A cylinder with its base centred at `frame.origin`, axis along `frame.z`.
    Cylinder {
        /// Placement.
        frame: Frame3,
        /// Radius.
        radius: f64,
        /// Height.
        height: f64,
    },
    /// A cone or frustum with its base centred at `frame.origin`, axis along `frame.z`.
    /// One radius may be zero (an apex).
    Cone {
        /// Placement.
        frame: Frame3,
        /// Radius at the base.
        bottom_radius: f64,
        /// Radius at the top.
        top_radius: f64,
        /// Height.
        height: f64,
    },
    /// A sphere centred at `frame.origin`, poles on `frame.z`.
    Sphere {
        /// Placement.
        frame: Frame3,
        /// Radius.
        radius: f64,
    },
    /// A torus centred at `frame.origin` around `frame.z`.
    Torus {
        /// Placement.
        frame: Frame3,
        /// Distance from the axis to the tube centre.
        major_radius: f64,
        /// Tube radius (less than `major_radius`).
        minor_radius: f64,
    },
}

/// Fillet radius specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletRadius {
    /// The same radius along the whole edge.
    Constant(f64),
}

/// Chamfer specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChamferSpec {
    /// Equal setback on both faces.
    EqualDistance(f64),
    /// Different setbacks on the two faces.
    TwoDistances(f64, f64),
    /// A setback on the first face and the bevel's angle to that face (radians).
    DistanceAngle(f64, f64),
}

/// How to draft faces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DraftSpec {
    /// The direction the part is pulled out of the mold. Drafted faces lean so that the
    /// part narrows along it.
    pub pull: UnitVector3,
    /// A point on the neutral plane (perpendicular to `pull`), where faces keep their
    /// size.
    pub neutral: Point3,
    /// Draft angle in radians, `|angle| < π/2`; negative leans faces the other way.
    pub angle: f64,
}

/// Which operations a kernel implements, so test harnesses can skip the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// [`ModelingKernel::primitive`].
    pub primitives: bool,
    /// [`ModelingKernel::extrude`].
    pub extrude: bool,
    /// [`ModelingKernel::revolve`].
    pub revolve: bool,
    /// [`ModelingKernel::boolean`] on solids bounded by planes.
    pub planar_booleans: bool,
    /// [`ModelingKernel::boolean`] on curved solids.
    pub curved_booleans: bool,
    /// [`ModelingKernel::fillet`] and [`ModelingKernel::chamfer`].
    pub blends: bool,
    /// [`ModelingKernel::shell`].
    pub shell: bool,
    /// [`ModelingKernel::draft`].
    pub draft: bool,
}

/// The swappable boundary between modeling features and the algorithms that build solids.
///
/// Object safe: `model` holds a `Box<dyn ModelingKernel>`. Every operation takes and
/// returns concrete [`Solid`] values plus [`ShapeHistory`].
pub trait ModelingKernel: std::fmt::Debug + Send + Sync {
    /// Human-readable kernel name, shown in diagnostics.
    fn name(&self) -> &str;

    /// Which operations this kernel implements.
    fn capabilities(&self) -> Capabilities;

    /// Build a primitive solid.
    fn primitive(&self, primitive: &Primitive, tol: Tolerance) -> OpResult;

    /// Sweep a planar profile linearly.
    fn extrude(&self, profile: &Profile, extent: &Extent, tol: Tolerance) -> OpResult;

    /// Revolve a planar profile about an axis lying in its plane by `angle` radians
    /// (`±2π` for a full revolution).
    fn revolve(&self, profile: &Profile, axis: &Axis, angle: f64, tol: Tolerance) -> OpResult;

    /// Combine a target with tool solids.
    fn boolean(&self, op: BooleanOp, target: &Solid, tools: &[Solid], tol: Tolerance) -> OpResult;

    /// Sweep a planar profile along a smooth path. The profile keeps its position
    /// relative to the path's start point; with [`SweepOrientation::Perpendicular`] it
    /// turns with the path.
    fn sweep(
        &self,
        profile: &Profile,
        path: &SweepPath,
        orientation: SweepOrientation,
        tol: Tolerance,
    ) -> OpResult {
        let _ = (profile, path, orientation, tol);
        Err(KernelError::Unsupported("sweep"))
    }

    /// Skin a solid through two or more planar sections, in order. Each section is one
    /// region without holes; loops may have different numbers of curves.
    fn loft(&self, sections: &[Profile], tol: Tolerance) -> OpResult {
        let _ = (sections, tol);
        Err(KernelError::Unsupported("loft"))
    }

    /// Round edges.
    fn fillet(
        &self,
        body: &Solid,
        edges: &[EdgeId],
        radius: &FilletRadius,
        tol: Tolerance,
    ) -> OpResult {
        let _ = (body, edges, radius, tol);
        Err(KernelError::Unsupported("fillet"))
    }

    /// Bevel edges.
    fn chamfer(
        &self,
        body: &Solid,
        edges: &[EdgeId],
        spec: &ChamferSpec,
        tol: Tolerance,
    ) -> OpResult {
        let _ = (body, edges, spec, tol);
        Err(KernelError::Unsupported("chamfer"))
    }

    /// Hollow a solid, removing `open_faces`.
    fn shell(
        &self,
        body: &Solid,
        open_faces: &[FaceId],
        thickness: f64,
        tol: Tolerance,
    ) -> OpResult {
        let _ = (body, open_faces, thickness, tol);
        Err(KernelError::Unsupported("shell"))
    }

    /// Tilt planar (and cylindrical, along the pull direction) faces for molding.
    fn draft(&self, body: &Solid, faces: &[FaceId], spec: &DraftSpec, tol: Tolerance) -> OpResult {
        let _ = (body, faces, spec, tol);
        Err(KernelError::Unsupported("draft"))
    }

    /// Reflect a solid in the plane through `plane.origin` normal to `plane.z`. The
    /// history maps every input entity to its reflection.
    fn mirror(&self, body: &Solid, plane: &Frame3, tol: Tolerance) -> OpResult {
        let _ = (body, plane, tol);
        Err(KernelError::Unsupported("mirror"))
    }

    /// Move (and uniformly scale) a solid. Entity ids are preserved.
    fn transform(&self, body: &Solid, xf: &Similarity3) -> OpResult;

    /// Triangulate a solid for display or export.
    fn tessellate(
        &self,
        body: &Solid,
        params: &TessellationParams,
    ) -> Result<BodyMesh, KernelError>;

    /// Volume, area, centroid and inertia.
    fn mass_properties(&self, body: &Solid, tol: Tolerance) -> Result<MassProperties, KernelError>;

    /// Topological and geometric validity issues; empty means valid.
    fn check(&self, body: &Solid) -> Vec<ValidityIssue>;
}

/// Placeholder kernel that rejects every operation. Lets the rest of the application be
/// wired up and tested without a real kernel.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullKernel;

impl ModelingKernel for NullKernel {
    fn name(&self) -> &str {
        "null"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    fn primitive(&self, _: &Primitive, _: Tolerance) -> OpResult {
        Err(KernelError::Unsupported("primitive"))
    }

    fn extrude(&self, _: &Profile, _: &Extent, _: Tolerance) -> OpResult {
        Err(KernelError::Unsupported("extrude"))
    }

    fn revolve(&self, _: &Profile, _: &Axis, _: f64, _: Tolerance) -> OpResult {
        Err(KernelError::Unsupported("revolve"))
    }

    fn boolean(&self, _: BooleanOp, _: &Solid, _: &[Solid], _: Tolerance) -> OpResult {
        Err(KernelError::Unsupported("boolean"))
    }

    fn transform(&self, _: &Solid, _: &Similarity3) -> OpResult {
        Err(KernelError::Unsupported("transform"))
    }

    fn tessellate(&self, _: &Solid, _: &TessellationParams) -> Result<BodyMesh, KernelError> {
        Err(KernelError::Unsupported("tessellate"))
    }

    fn mass_properties(&self, _: &Solid, _: Tolerance) -> Result<MassProperties, KernelError> {
        Err(KernelError::Unsupported("mass properties"))
    }

    fn check(&self, _: &Solid) -> Vec<ValidityIssue> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_kernel_is_object_safe_and_rejects() {
        let kernel: Box<dyn ModelingKernel> = Box::new(NullKernel);
        let p = Primitive::Sphere {
            frame: Frame3::world(),
            radius: 1.0,
        };
        let err = kernel.primitive(&p, Tolerance::DEFAULT).unwrap_err();
        assert_eq!(err, KernelError::Unsupported("primitive"));
    }
}
