//! Model: the parametric document.
//!
//! A [`Document`] holds a Fusion-360-style design: a component tree with a root component,
//! user and model [parameters](params) defined by unit-aware [expressions](expr), and an
//! ordered timeline of [features](feature) (sketches, extrudes, fillets, patterns,
//! construction geometry, ...). Regenerating the timeline through a kernel produces the
//! bodies; editing a parameter, suppressing, reordering or rolling back recomputes from
//! the first affected feature.
//!
//! # Design rules
//!
//! - All edits go through reversible changes so undo/redo is uniform; see [`history`].
//! - Features reference geometry by persistent names that survive regeneration, never by
//!   kernel handles; see [`naming`] and `crates/model/README.md`.
//! - Regeneration ([`regen`]) solves sketches with `c360-sketch` and builds bodies through
//!   the `c360_kernel::ModelingKernel` trait, so the kernel can be swapped.
//! - The document is UI-agnostic: `ui` observes it, `io` wraps its serialized form.

pub mod assembly;
pub mod bom;
pub mod component;
pub mod contact;
pub mod document;
pub mod expr;
pub mod feature;
pub mod history;
pub mod ids;
pub mod import;
pub mod joint;
pub mod material;
pub mod naming;
pub mod params;
pub mod regen;
pub mod sketch;
pub mod sketch_tools;
pub mod threads;
pub mod units;

pub use component::{Component, ComponentTree, DesignLink, Occurrence, Placement};
pub use document::{Document, DocumentData, DocumentSettings, FeatureNode, ModelError};
pub use feature::{Feature, FeatureKind};
pub use history::UndoStack;
pub use ids::{BodyId, ComponentId, FeatureId, OccurrenceId, ParamId, SketchEntityId};
pub use import::{ImportFeature, ImportPayload, MeshData, StepBodies, StepData};
pub use naming::{AxisRef, PlaneRef, PointRef, TopoRef};
pub use params::{Parameter, ParameterTable};
pub use regen::{
    Body, FeatureStatus, Instance, MeshBody, Regeneration, SketchGeometry, regenerate,
};
pub use units::{Dimension, Unit};
