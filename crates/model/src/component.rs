//! The component tree.
//!
//! As in Fusion 360, a design has one root component. Every component owns its own origin
//! (three planes, three axes, a point), bodies, sketches and construction geometry, and can
//! contain occurrences of child components, each with its own placement. Features record
//! which component they belong to; the timeline itself is shared by the whole design.

use std::collections::BTreeMap;

use c360_core_math::{Rigid3, Vector3, nalgebra};
use serde::{Deserialize, Serialize};

use crate::ids::{ComponentId, OccurrenceId};

/// A rigid placement stored as translation (mm) plus a unit quaternion `[w, x, y, z]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// Translation in mm.
    pub translation: [f64; 3],
    /// Rotation quaternion `[w, x, y, z]`.
    pub rotation: [f64; 4],
}

impl Default for Placement {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Placement {
    /// No translation, no rotation.
    pub const IDENTITY: Self = Self {
        translation: [0.0; 3],
        rotation: [1.0, 0.0, 0.0, 0.0],
    };

    /// As a nalgebra isometry.
    pub fn to_isometry(&self) -> Rigid3 {
        let [w, x, y, z] = self.rotation;
        let q = nalgebra::UnitQuaternion::from_quaternion(nalgebra::Quaternion::new(w, x, y, z));
        Rigid3::from_parts(Vector3::from(self.translation).into(), q)
    }

    /// From a nalgebra isometry.
    pub fn from_isometry(iso: &Rigid3) -> Self {
        let q = iso.rotation.quaternion();
        Self {
            translation: iso.translation.vector.into(),
            rotation: [q.w, q.i, q.j, q.k],
        }
    }
}

/// A placed instance of a component inside its parent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Occurrence {
    /// Stable id.
    pub id: OccurrenceId,
    /// The component placed.
    pub component: ComponentId,
    /// Placement relative to the parent component.
    pub placement: Placement,
    /// Grounded occurrences cannot be moved by joints or drags.
    #[serde(default)]
    pub grounded: bool,
    /// Hidden occurrences are not drawn.
    #[serde(default = "default_true")]
    pub visible: bool,
}

fn default_true() -> bool {
    true
}

/// A component definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Component {
    /// Stable id.
    pub id: ComponentId,
    /// Display name.
    pub name: String,
    /// Optional part number for BOMs.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part_number: String,
    /// Physical material name (see [`crate::material`]); bodies without their own use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Set when the component is another design inserted by reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<DesignLink>,
    /// Child occurrences in browser order.
    #[serde(default)]
    pub occurrences: Vec<Occurrence>,
}

/// Where a linked component's contents come from: another design file, and the version
/// of it that was inserted (its design hash), so a newer version can be offered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignLink {
    /// The source design file.
    pub path: String,
    /// Design hash of the source when it was last inserted or updated.
    pub version: String,
}

/// Errors from editing the component tree.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ComponentError {
    /// No such component.
    #[error("component {0} does not exist")]
    NotFound(ComponentId),
    /// No such occurrence.
    #[error("occurrence {0} does not exist")]
    OccurrenceNotFound(OccurrenceId),
    /// The root component cannot be removed or placed.
    #[error("the root component cannot be removed or placed inside another component")]
    Root,
    /// Placing the component would make it contain itself.
    #[error("placing {child} inside {parent} would make a component contain itself")]
    Recursive {
        /// The would-be parent.
        parent: ComponentId,
        /// The component being placed.
        child: ComponentId,
    },
    /// The component is still placed somewhere.
    #[error("component {0} still has occurrences")]
    InUse(ComponentId),
}

/// All components of a design, rooted at [`ComponentTree::root`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentTree {
    root: ComponentId,
    components: BTreeMap<ComponentId, Component>,
}

impl ComponentTree {
    /// A tree with only a root component.
    pub fn new(root: ComponentId, name: impl Into<String>) -> Self {
        let root_component = Component {
            id: root,
            name: name.into(),
            part_number: String::new(),
            material: None,
            link: None,
            occurrences: Vec::new(),
        };
        Self {
            root,
            components: BTreeMap::from([(root, root_component)]),
        }
    }

    /// The root component's id.
    pub fn root(&self) -> ComponentId {
        self.root
    }

    /// Look up a component.
    pub fn get(&self, id: ComponentId) -> Option<&Component> {
        self.components.get(&id)
    }

    /// All components in id order.
    pub fn iter(&self) -> impl Iterator<Item = &Component> {
        self.components.values()
    }

    /// Whether `id` exists.
    pub fn contains(&self, id: ComponentId) -> bool {
        self.components.contains_key(&id)
    }

    /// The component containing occurrence `occ`, and the occurrence's index in it.
    pub fn find_occurrence(&self, occ: OccurrenceId) -> Option<(ComponentId, usize)> {
        self.components.values().find_map(|c| {
            c.occurrences
                .iter()
                .position(|o| o.id == occ)
                .map(|i| (c.id, i))
        })
    }

    /// Whether `ancestor` contains `descendant` (directly or deeper), or they are equal.
    pub fn contains_transitively(&self, ancestor: ComponentId, descendant: ComponentId) -> bool {
        if ancestor == descendant {
            return true;
        }
        let mut stack = vec![ancestor];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(c) = stack.pop() {
            if !seen.insert(c) {
                continue;
            }
            if let Some(comp) = self.components.get(&c) {
                for o in &comp.occurrences {
                    if o.component == descendant {
                        return true;
                    }
                    stack.push(o.component);
                }
            }
        }
        false
    }

    /// Insert a new component definition (not yet placed anywhere).
    pub(crate) fn insert_component(&mut self, component: Component) {
        self.components.insert(component.id, component);
    }

    /// Replace a component definition, returning the old one.
    pub(crate) fn replace_component(
        &mut self,
        component: Component,
    ) -> Result<Component, ComponentError> {
        let slot = self
            .components
            .get_mut(&component.id)
            .ok_or(ComponentError::NotFound(component.id))?;
        for o in &component.occurrences {
            if o.component == self.root {
                return Err(ComponentError::Root);
            }
        }
        let old = std::mem::replace(slot, component);
        // Reject edits that make the graph cyclic.
        let id = old.id;
        let new_children: Vec<ComponentId> = self.components[&id]
            .occurrences
            .iter()
            .map(|o| o.component)
            .collect();
        for child in new_children {
            if !self.components.contains_key(&child) || self.contains_transitively(child, id) {
                let bad = std::mem::replace(self.components.get_mut(&id).expect("exists"), old);
                return Err(if self.components.contains_key(&child) {
                    ComponentError::Recursive {
                        parent: bad.id,
                        child,
                    }
                } else {
                    ComponentError::NotFound(child)
                });
            }
        }
        Ok(old)
    }

    /// Remove an unplaced, non-root component definition.
    pub(crate) fn remove_component(
        &mut self,
        id: ComponentId,
    ) -> Result<Component, ComponentError> {
        if id == self.root {
            return Err(ComponentError::Root);
        }
        if self
            .components
            .values()
            .any(|c| c.occurrences.iter().any(|o| o.component == id))
        {
            return Err(ComponentError::InUse(id));
        }
        self.components
            .remove(&id)
            .ok_or(ComponentError::NotFound(id))
    }

    /// World placement of every occurrence path, depth first from the root. Each entry is
    /// the chain of occurrences from the root and the accumulated placement.
    pub fn flatten(&self) -> Vec<(Vec<OccurrenceId>, ComponentId, Rigid3)> {
        self.flatten_with(&|o| o.placement.to_isometry())
    }

    /// [`ComponentTree::flatten`] with each occurrence placed by `placement` instead of
    /// its stored placement.
    pub fn flatten_with(
        &self,
        placement: &dyn Fn(&Occurrence) -> Rigid3,
    ) -> Vec<(Vec<OccurrenceId>, ComponentId, Rigid3)> {
        let mut out = Vec::new();
        self.flatten_into(
            self.root,
            Vec::new(),
            Rigid3::identity(),
            placement,
            &mut out,
        );
        out
    }

    fn flatten_into(
        &self,
        component: ComponentId,
        path: Vec<OccurrenceId>,
        world: Rigid3,
        placement: &dyn Fn(&Occurrence) -> Rigid3,
        out: &mut Vec<(Vec<OccurrenceId>, ComponentId, Rigid3)>,
    ) {
        out.push((path.clone(), component, world));
        if let Some(c) = self.components.get(&component) {
            for o in &c.occurrences {
                // Loaded data is not validated for cycles; never recurse into a component
                // that is already on the current path.
                if out
                    .iter()
                    .any(|(p, c, _)| *c == o.component && path.starts_with(p))
                {
                    continue;
                }
                let mut p = path.clone();
                p.push(o.id);
                self.flatten_into(o.component, p, world * placement(o), placement, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn component(id: u64, name: &str) -> Component {
        Component {
            id: ComponentId(id),
            name: name.into(),
            part_number: String::new(),
            material: None,
            link: None,
            occurrences: Vec::new(),
        }
    }

    fn place(parent: &mut Component, occ: u64, child: u64, x: f64) {
        parent.occurrences.push(Occurrence {
            id: OccurrenceId(occ),
            component: ComponentId(child),
            placement: Placement {
                translation: [x, 0.0, 0.0],
                ..Placement::IDENTITY
            },
            grounded: false,
            visible: true,
        });
    }

    #[test]
    fn nested_placements_accumulate_and_cycles_are_rejected() {
        let mut tree = ComponentTree::new(ComponentId(1), "Root");
        tree.insert_component(component(2, "Wheel"));
        tree.insert_component(component(3, "Bolt"));

        let mut root = tree.get(ComponentId(1)).unwrap().clone();
        place(&mut root, 10, 2, 100.0);
        tree.replace_component(root).unwrap();
        let mut wheel = tree.get(ComponentId(2)).unwrap().clone();
        place(&mut wheel, 11, 3, 5.0);
        tree.replace_component(wheel).unwrap();

        let flat = tree.flatten();
        assert_eq!(flat.len(), 3);
        let (path, comp, placement) = &flat[2];
        assert_eq!(path, &[OccurrenceId(10), OccurrenceId(11)]);
        assert_eq!(*comp, ComponentId(3));
        assert!((placement.translation.vector.x - 105.0).abs() < 1e-12);

        // Bolt may not contain Wheel, which contains Bolt.
        let mut bolt = tree.get(ComponentId(3)).unwrap().clone();
        place(&mut bolt, 12, 2, 0.0);
        assert!(matches!(
            tree.replace_component(bolt),
            Err(ComponentError::Recursive { .. })
        ));
        assert!(tree.get(ComponentId(3)).unwrap().occurrences.is_empty());

        assert_eq!(
            tree.remove_component(ComponentId(3)),
            Err(ComponentError::InUse(ComponentId(3)))
        );
        assert_eq!(
            tree.remove_component(ComponentId(1)),
            Err(ComponentError::Root)
        );
        assert_eq!(
            tree.find_occurrence(OccurrenceId(11)),
            Some((ComponentId(2), 0))
        );
    }

    #[test]
    fn flatten_survives_cycles_in_loaded_data() {
        let mut tree = ComponentTree::new(ComponentId(1), "Root");
        let mut a = component(2, "A");
        let mut b = component(3, "B");
        place(&mut a, 10, 3, 0.0);
        place(&mut b, 11, 2, 0.0);
        tree.insert_component(a);
        tree.insert_component(b);
        let mut root = tree.get(ComponentId(1)).unwrap().clone();
        place(&mut root, 12, 2, 0.0);
        // Bypass validation, as a corrupt file would.
        tree.components.insert(root.id, root);
        assert_eq!(tree.flatten().len(), 3);
    }

    #[test]
    fn placement_round_trips_through_isometry() {
        let iso = Rigid3::new(
            Vector3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, std::f64::consts::FRAC_PI_2),
        );
        let p = Placement::from_isometry(&iso);
        let back = p.to_isometry();
        assert!((back.translation.vector - iso.translation.vector).norm() < 1e-12);
        assert!(back.rotation.angle_to(&iso.rotation) < 1e-12);
    }
}
