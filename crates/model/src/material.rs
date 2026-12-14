//! Physical materials: the library, and which material a body has.
//!
//! A body takes its own material if one is assigned, otherwise its component's, otherwise
//! [`DEFAULT`] (Steel, as in Fusion). Materials are stored by name so that files stay
//! readable and a renamed library entry only falls back to the default.

use crate::document::Document;
use crate::ids::{BodyId, ComponentId};

/// An engineering material.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    /// Library name, as stored in documents.
    pub name: &'static str,
    /// Density in g/cm³.
    pub density: f64,
}

/// The material library, densities in g/cm³ at room temperature.
pub const LIBRARY: &[Material] = &[
    Material {
        name: "Steel",
        density: 7.85,
    },
    Material {
        name: "Stainless Steel",
        density: 8.00,
    },
    Material {
        name: "Aluminum 6061",
        density: 2.70,
    },
    Material {
        name: "Brass",
        density: 8.50,
    },
    Material {
        name: "Copper",
        density: 8.96,
    },
    Material {
        name: "Titanium",
        density: 4.43,
    },
    Material {
        name: "ABS Plastic",
        density: 1.04,
    },
    Material {
        name: "PLA Plastic",
        density: 1.24,
    },
    Material {
        name: "Nylon 6/6",
        density: 1.14,
    },
    Material {
        name: "Polycarbonate",
        density: 1.20,
    },
    Material {
        name: "Oak",
        density: 0.75,
    },
    Material {
        name: "Water",
        density: 1.00,
    },
];

/// The material of bodies nothing was assigned to.
pub const DEFAULT: Material = LIBRARY[0];

/// The library entry called `name`.
pub fn find(name: &str) -> Option<&'static Material> {
    LIBRARY.iter().find(|m| m.name == name)
}

/// The material assigned to a component itself, if any.
pub fn of_component(doc: &Document, component: ComponentId) -> Option<&'static Material> {
    doc.components()
        .get(component)
        .and_then(|c| c.material.as_deref())
        .and_then(find)
}

/// The material of `body`, which belongs to `component`.
pub fn of_body(doc: &Document, body: BodyId, component: ComponentId) -> &'static Material {
    doc.data()
        .body_materials
        .get(&body)
        .and_then(|m| find(m))
        .or_else(|| of_component(doc, component))
        .unwrap_or(&DEFAULT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_names_are_unique_and_densities_positive() {
        for (i, m) in LIBRARY.iter().enumerate() {
            assert!(m.density > 0.0, "{}", m.name);
            assert!(
                LIBRARY[i + 1..].iter().all(|n| n.name != m.name),
                "{}",
                m.name
            );
        }
        assert_eq!(find("Aluminum 6061").unwrap().density, 2.70);
        assert!(find("Unobtainium").is_none());
    }
}
