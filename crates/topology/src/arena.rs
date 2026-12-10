//! Typed ids and the arena that owns topological entities.

use std::fmt;
use std::marker::PhantomData;
use std::ops::{Index, IndexMut};

/// A typed index into a [`Solid`](crate::Solid)'s entity arena.
///
/// Ids are never reused within one solid: removing an entity leaves a hole, so an id that
/// was valid once can be detected as stale rather than silently aliasing a new entity.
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
impl<T> PartialOrd for Id<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for Id<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.index.cmp(&other.index)
    }
}
impl<T> std::hash::Hash for Id<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.index.hash(state);
    }
}
impl<T> fmt::Debug for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = std::any::type_name::<T>();
        let short = name.rsplit("::").next().unwrap_or(name);
        write!(f, "{short}#{}", self.index)
    }
}

/// Append-only storage for one kind of entity, addressed by [`Id`].
#[derive(Clone)]
pub struct Arena<T> {
    items: Vec<Option<T>>,
    live: usize,
}

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            live: 0,
        }
    }
}

impl<T: fmt::Debug> fmt::Debug for Arena<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<T> Arena<T> {
    /// The id the next [`insert`](Self::insert) will return.
    pub fn next_id(&self) -> Id<T> {
        Id::new(u32::try_from(self.items.len()).expect("arena exceeds u32::MAX entities"))
    }

    /// Store an entity and return its id.
    pub fn insert(&mut self, value: T) -> Id<T> {
        let id = self.next_id();
        self.items.push(Some(value));
        self.live += 1;
        id
    }

    /// The entity with this id, or `None` if it was removed or never existed.
    pub fn get(&self, id: Id<T>) -> Option<&T> {
        self.items.get(id.index as usize).and_then(Option::as_ref)
    }

    /// Mutable access to the entity with this id.
    pub fn get_mut(&mut self, id: Id<T>) -> Option<&mut T> {
        self.items
            .get_mut(id.index as usize)
            .and_then(Option::as_mut)
    }

    /// Whether `id` refers to a live entity.
    pub fn contains(&self, id: Id<T>) -> bool {
        self.get(id).is_some()
    }

    /// Remove an entity, returning it. Its id is never reused.
    pub fn remove(&mut self, id: Id<T>) -> Option<T> {
        let removed = self.items.get_mut(id.index as usize).and_then(Option::take);
        if removed.is_some() {
            self.live -= 1;
        }
        removed
    }

    /// Number of live entities.
    pub fn len(&self) -> usize {
        self.live
    }

    /// Whether there are no live entities.
    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// Live entities with their ids, in id order.
    pub fn iter(&self) -> impl Iterator<Item = (Id<T>, &T)> + '_ {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| item.as_ref().map(|v| (Id::new(i as u32), v)))
    }

    /// Mutable iteration over live entities.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (Id<T>, &mut T)> + '_ {
        self.items
            .iter_mut()
            .enumerate()
            .filter_map(|(i, item)| item.as_mut().map(|v| (Id::new(i as u32), v)))
    }

    /// Ids of live entities, in id order.
    pub fn ids(&self) -> impl Iterator<Item = Id<T>> + '_ {
        self.iter().map(|(id, _)| id)
    }
}

impl<T> Index<Id<T>> for Arena<T> {
    type Output = T;

    fn index(&self, id: Id<T>) -> &T {
        self.get(id)
            .unwrap_or_else(|| panic!("stale or foreign id {id:?}"))
    }
}

impl<T> IndexMut<Id<T>> for Arena<T> {
    fn index_mut(&mut self, id: Id<T>) -> &mut T {
        self.get_mut(id)
            .unwrap_or_else(|| panic!("stale or foreign id {id:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_not_reused_after_removal() {
        let mut arena = Arena::default();
        let a = arena.insert(1);
        let b = arena.insert(2);
        assert_eq!(arena.remove(a), Some(1));
        let c = arena.insert(3);
        assert_ne!(a, c);
        assert!(arena.get(a).is_none());
        assert_eq!(arena[b], 2);
        assert_eq!(arena.len(), 2);
        assert_eq!(arena.ids().collect::<Vec<_>>(), vec![b, c]);
    }

    #[test]
    fn debug_shows_type_and_index() {
        let id: Id<crate::Face> = Id::new(7);
        assert_eq!(format!("{id:?}"), "Face#7");
    }
}
