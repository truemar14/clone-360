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
//! - The model talks to geometry only through traits it defines (sketch solving today),
//!   so `c360-kernel` and `c360-sketch` can be wired in without changing feature data.
//! - The document is UI-agnostic: `ui` observes it, `io` wraps its serialized form.

pub mod component;
pub mod document;
pub mod expr;
pub mod feature;
pub mod history;
pub mod ids;
pub mod naming;
pub mod params;
pub mod sketch;
pub mod units;

pub use component::{Component, ComponentTree, Occurrence, Placement};
pub use document::{Document, DocumentData, DocumentSettings, FeatureNode, ModelError};
pub use feature::{Feature, FeatureKind};
pub use history::UndoStack;
pub use ids::{BodyId, ComponentId, FeatureId, OccurrenceId, ParamId, SketchEntityId};
pub use naming::{AxisRef, PlaneRef, PointRef, TopoRef};
pub use params::{Parameter, ParameterTable};
pub use units::{Dimension, Unit};
