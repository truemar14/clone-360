//! Joints, joint origins, rigid groups and motion links: the timeline entries that position
//! components relative to each other.
//!
//! As in Fusion 360, a joint connects a point and direction (a *joint origin*) on one
//! occurrence to one on another. Component one moves so its origin lands on component
//! two's, and the joint type says which relative motions stay free afterwards. The
//! solver is in [`crate::assembly`]; regeneration resolves every joint's origins on the
//! bodies, solves the assembly, and places the bodies where it lands.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::component::Placement;
use crate::ids::{FeatureId, OccurrenceId, ParamId};
use crate::naming::{PointRef, TopoRef};

/// The motion a joint leaves free, in the joint's frame (Z is the joint axis).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JointType {
    /// No relative motion.
    Rigid,
    /// Rotation about Z.
    Revolute,
    /// Translation along Z.
    Slider,
    /// Rotation about and translation along Z.
    Cylindrical,
    /// Rotation about Z and translation along X.
    PinSlot,
    /// Translation in the XY plane and rotation about Z.
    Planar,
    /// Any rotation about the origin.
    Ball,
}

/// One free motion of a joint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dof {
    /// Rotation about the joint Z axis (radians).
    RotateZ,
    /// Translation along X (mm).
    SlideX,
    /// Translation along Y (mm).
    SlideY,
    /// Translation along Z (mm).
    SlideZ,
}

impl Dof {
    /// Whether the value is an angle.
    pub fn is_angle(self) -> bool {
        self == Dof::RotateZ
    }
}

impl JointType {
    /// Every joint type, in Fusion's menu order.
    pub const ALL: [JointType; 7] = [
        JointType::Rigid,
        JointType::Revolute,
        JointType::Slider,
        JointType::Cylindrical,
        JointType::PinSlot,
        JointType::Planar,
        JointType::Ball,
    ];

    /// The motions with a value that can be driven, limited and linked. A ball joint's
    /// three rotations are free but have no single value, so it lists none.
    pub fn dofs(self) -> &'static [Dof] {
        match self {
            JointType::Rigid | JointType::Ball => &[],
            JointType::Revolute => &[Dof::RotateZ],
            JointType::Slider => &[Dof::SlideZ],
            JointType::Cylindrical => &[Dof::RotateZ, Dof::SlideZ],
            JointType::PinSlot => &[Dof::RotateZ, Dof::SlideX],
            JointType::Planar => &[Dof::SlideX, Dof::SlideY, Dof::RotateZ],
        }
    }

    /// The name shown in the UI.
    pub fn label(self) -> &'static str {
        match self {
            JointType::Rigid => "Rigid",
            JointType::Revolute => "Revolute",
            JointType::Slider => "Slider",
            JointType::Cylindrical => "Cylindrical",
            JointType::PinSlot => "Pin-slot",
            JointType::Planar => "Planar",
            JointType::Ball => "Ball",
        }
    }
}

/// Which point of a picked edge or face the joint origin snaps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Snap {
    /// The centre: of a circle or arc, of a planar face, or the middle of a cylinder's
    /// axis; the midpoint of anything else.
    #[default]
    Center,
    /// The start of an edge, or the start of a cylinder or cone along its axis.
    Start,
    /// The end of an edge, or the end of a cylinder or cone along its axis.
    End,
}

/// The geometry a joint origin is taken from, in one component's space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JointGeometry {
    /// The component's own origin (its Z axis).
    Origin,
    /// A face: a planar face gives its centre and normal; a cylinder, cone, sphere or
    /// torus a point on its axis and the axis.
    Face {
        /// The face.
        face: TopoRef,
        /// Where on it.
        #[serde(default)]
        snap: Snap,
    },
    /// An edge: a circle or arc gives its centre (or an end) and its normal; a straight
    /// edge a point on it and its direction.
    Edge {
        /// The edge.
        edge: TopoRef,
        /// Where on it.
        #[serde(default)]
        snap: Snap,
    },
    /// A point (a sketch point gives its sketch's normal, others the component Z axis).
    Point(PointRef),
    /// A joint origin feature of the component.
    JointOrigin(FeatureId),
    /// A fixed frame in the component's space (as-built joints).
    Frame(Placement),
}

impl JointGeometry {
    /// Features this geometry depends on.
    pub fn features(&self) -> BTreeSet<FeatureId> {
        match self {
            JointGeometry::Origin | JointGeometry::Frame(_) => BTreeSet::new(),
            JointGeometry::Face { face: r, .. } | JointGeometry::Edge { edge: r, .. } => {
                r.features()
            }
            JointGeometry::Point(p) => p.features(),
            JointGeometry::JointOrigin(f) => BTreeSet::from([*f]),
        }
    }
}

/// One end of a joint: an occurrence and the geometry on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JointSide {
    /// The occurrence path from the root component (empty: the root component itself).
    pub occurrence: Vec<OccurrenceId>,
    /// The origin on it.
    pub geometry: JointGeometry,
}

/// Limits of one motion of a joint, in mm or radians.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct DofLimits {
    /// Lowest value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// Highest value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Where the joint returns after a drag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest: Option<f64>,
}

impl DofLimits {
    /// Whether nothing is set.
    pub fn is_empty(&self) -> bool {
        self.min.is_none() && self.max.is_none() && self.rest.is_none()
    }

    /// `value` pulled inside `[min, max]`.
    pub fn clamp(&self, value: f64) -> f64 {
        let v = self.min.map_or(value, |m| value.max(m));
        self.max.map_or(v, |m| v.min(m))
    }
}

/// A joint between two occurrences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JointFeature {
    /// The motion left free.
    pub kind: JointType,
    /// Component one: the one that moves onto component two when the joint is made.
    pub one: JointSide,
    /// Component two.
    pub two: JointSide,
    /// Turn component one over (rotate half a turn about the joint X axis).
    #[serde(default)]
    pub flip: bool,
    /// Rotation of component one about the joint axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<ParamId>,
    /// Offset of component one along the joint axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<ParamId>,
    /// Limits of each motion, in the order of [`JointType::dofs`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<DofLimits>,
    /// Hold every free motion at its current value.
    #[serde(default)]
    pub locked: bool,
    /// Made with As-built Joint (component two's origin was taken where component one's
    /// sits).
    #[serde(default)]
    pub as_built: bool,
}

impl JointFeature {
    /// The limits of motion `i` (none when unset).
    pub fn limit(&self, i: usize) -> DofLimits {
        self.limits.get(i).copied().unwrap_or_default()
    }
}

/// A named joint origin in a component, for joints to snap to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JointOriginFeature {
    /// Where it is taken from.
    pub geometry: JointGeometry,
    /// Turn it over.
    #[serde(default)]
    pub flip: bool,
    /// Rotation about its Z axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<ParamId>,
    /// Offset along its Z axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<ParamId>,
}

/// Occurrences that move together as one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RigidGroupFeature {
    /// The occurrence paths (two or more).
    pub occurrences: Vec<Vec<OccurrenceId>>,
}

/// One motion of a joint, as used by a motion link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct JointDof {
    /// The joint feature.
    pub joint: FeatureId,
    /// Index into its [`JointType::dofs`].
    pub dof: usize,
}

/// Two joint motions coupled at a fixed ratio: when `first` moves by `first_value`,
/// `second` moves by `second_value` (gears, rack and pinion, lead screws).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionLinkFeature {
    /// The driving motion.
    pub first: JointDof,
    /// The driven motion.
    pub second: JointDof,
    /// How far `first` moves (mm or radians)...
    pub first_value: f64,
    /// ...while `second` moves this far.
    pub second_value: f64,
    /// Move `second` the other way.
    #[serde(default)]
    pub reverse: bool,
}

/// Components that may not pass through each other while dragged or animated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContactSetFeature {
    /// The occurrence paths (two or more).
    pub occurrences: Vec<Vec<OccurrenceId>>,
}
