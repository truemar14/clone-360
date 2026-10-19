//! Topology: the boundary representation (B-rep) graph.
//!
//! A [`Solid`] is bounded by shells, shells by faces, faces by loops of oriented edges,
//! and edges by vertices. Topology says how pieces connect; the shape of each piece is a
//! reference into `geometry`.
//!
//! # API direction
//!
//! - Entities live in arenas owned by a `Body` and are addressed by typed ids
//!   ([`VertexId`], [`EdgeId`], [`FaceId`], ...), not by pointers, so bodies are cheap to
//!   clone, diff and serialise.
//! - Ids are stable across edits where possible; persistent naming (mapping a face in an
//!   old version to the same face after a recompute) is built on top of them in `model`.
//! - Euler operators and validity checks (manifoldness, closed shells, orientation) will
//!   live here; modeling algorithms that create topology live in `kernel`.

use std::marker::PhantomData;

/// A typed index into a body's entity arena.
#[derive(Debug)]
pub struct Id<T> {
    index: u32,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Id<T> {
    /// Wrap a raw arena index.
    pub const fn new(index: u32) -> Self {
        Self {
            index,
            _marker: PhantomData,
        }
    }

    /// The raw arena index.
    pub const fn index(self) -> u32 {
        self.index
    }
}

// Manual impls so `T` does not need to implement these traits.
impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Id<T> {}
impl<T> PartialEq for Id<T> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}
impl<T> Eq for Id<T> {}
impl<T> std::hash::Hash for Id<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.index.hash(state);
    }
}

/// Marker for vertex ids.
#[derive(Debug)]
pub enum Vertex {}
/// Marker for edge ids.
#[derive(Debug)]
pub enum Edge {}
/// Marker for face ids.
#[derive(Debug)]
pub enum Face {}
/// Marker for shell ids.
#[derive(Debug)]
pub enum Shell {}

/// Identifies a vertex within a body.
pub type VertexId = Id<Vertex>;
/// Identifies an edge within a body.
pub type EdgeId = Id<Edge>;
/// Identifies a face within a body.
pub type FaceId = Id<Face>;
/// Identifies a shell within a body.
pub type ShellId = Id<Shell>;

/// A closed volume bounded by one outer shell and zero or more inner (void) shells.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Solid {
    /// Shells bounding the solid; the first is the outer boundary.
    pub shells: Vec<ShellId>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_compare_by_index() {
        let a = FaceId::new(3);
        let b = FaceId::new(3);
        assert_eq!(a, b);
        assert_eq!(a.index(), 3);
    }
}
