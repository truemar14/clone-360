//! Typed identifiers for everything a [`Document`](crate::Document) owns.
//!
//! Ids are plain integers wrapped in a newtype per kind so a feature id can never be passed
//! where a parameter id is expected. They are allocated once from the document's
//! [`IdAllocator`] and never reused, so they stay valid in saved files, in undo history and
//! across regenerations.

use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub u64);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($prefix, "{}"), self.0)
            }
        }
    };
}

id_type!(
    /// A feature in the design timeline.
    FeatureId,
    "F"
);
id_type!(
    /// A user or model parameter.
    ParamId,
    "P"
);
id_type!(
    /// A component definition in the component tree.
    ComponentId,
    "C"
);
id_type!(
    /// One placement (occurrence) of a component inside its parent.
    OccurrenceId,
    "O"
);

/// An entity (point or curve) inside one sketch. Unique only within that sketch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SketchEntityId(pub u32);

impl fmt::Display for SketchEntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "S{}", self.0)
    }
}

/// A solid or surface body.
///
/// Bodies are identified by the feature that created them plus an ordinal among that
/// feature's new bodies. That makes the id deterministic: regenerating the timeline
/// recreates the same `BodyId`s, so later features that target "Body 2" keep working.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BodyId {
    /// The feature that created the body.
    pub feature: FeatureId,
    /// Index among the new bodies that feature produced, in kernel output order.
    pub index: u32,
}

impl fmt::Display for BodyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.B{}", self.feature, self.index)
    }
}

/// Hands out fresh ids. Serialized with the document so ids never collide after a reload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdAllocator {
    next: u64,
}

impl Default for IdAllocator {
    fn default() -> Self {
        Self { next: 1 }
    }
}

impl IdAllocator {
    fn bump(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    /// A fresh feature id.
    pub fn feature(&mut self) -> FeatureId {
        FeatureId(self.bump())
    }

    /// A fresh parameter id.
    pub fn param(&mut self) -> ParamId {
        ParamId(self.bump())
    }

    /// A fresh component id.
    pub fn component(&mut self) -> ComponentId {
        ComponentId(self.bump())
    }

    /// A fresh occurrence id.
    pub fn occurrence(&mut self) -> OccurrenceId {
        OccurrenceId(self.bump())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_across_kinds_and_display_with_prefix() {
        let mut ids = IdAllocator::default();
        let f = ids.feature();
        let p = ids.param();
        assert_ne!(f.0, p.0);
        assert_eq!(f.to_string(), "F1");
        assert_eq!(p.to_string(), "P2");
        let body = BodyId {
            feature: f,
            index: 0,
        };
        assert_eq!(body.to_string(), "F1.B0");
    }
}
