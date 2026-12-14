//! Linked designs: another `.c360` file inserted as a component by reference.
//!
//! Inserting reads the source design, regenerates it and stores its bodies (every placed
//! copy, where the source shows it) as exact STEP geometry in an Import feature of a new
//! component. The component remembers the file and its design hash; when the file's hash
//! changes, the design offers to update, which swaps in the new bodies in one undo step.
//! Face names of the imported bodies follow file order, so joints on a linked component
//! keep their faces as long as the source keeps its bodies and faces in order.

use std::path::Path;

use c360_kernel::{RustKernel, Solid};
use c360_model::{
    ComponentId, DesignLink, Document, Feature, FeatureId, FeatureKind, ImportFeature,
    ImportPayload, ModelError, StepData,
};

/// A source design read for linking.
#[derive(Debug, Clone)]
pub struct LinkedDesign {
    /// Component name: the file's stem.
    pub name: String,
    /// The file's design hash.
    pub version: String,
    /// Its bodies as STEP.
    pub data: StepData,
    /// How many bodies.
    pub bodies: usize,
}

/// The design hash of the file at `path`, without regenerating it.
pub fn version_of(path: &Path) -> Result<String, String> {
    c360_io::native::load(path)
        .map(|f| f.manifest.design_hash)
        .map_err(|e| e.to_string())
}

/// Read and regenerate the design at `path`.
pub fn read_design(path: &Path) -> Result<LinkedDesign, String> {
    let file = c360_io::native::load(path).map_err(|e| e.to_string())?;
    let version = file.manifest.design_hash.clone();
    let doc = file.into_document();
    let regen = c360_model::regenerate(&doc, &RustKernel);
    let mut solids: Vec<(String, Solid)> = Vec::new();
    for body in &regen.bodies {
        let base = doc
            .data()
            .body_names
            .get(&body.id)
            .cloned()
            .unwrap_or_else(|| format!("Body{}", solids.len() + 1));
        for (i, (index, _)) in regen.instances_of(body.component).enumerate() {
            let mut solid = body.solid.clone();
            let offset = regen.instance_offset(body.component, index);
            if offset != c360_core_math::Rigid3::identity() {
                solid
                    .transform(&c360_core_math::Similarity3::from_isometry(offset, 1.0))
                    .map_err(|e| e.to_string())?;
            }
            let name = if i == 0 {
                base.clone()
            } else {
                format!("{base} ({})", i + 1)
            };
            solids.push((name, solid));
        }
    }
    if solids.is_empty() {
        return Err("the design has no solid bodies".into());
    }
    let name = path
        .file_stem()
        .map_or_else(|| "Linked".to_owned(), |s| s.to_string_lossy().into_owned());
    let refs: Vec<(&str, &Solid)> = solids.iter().map(|(n, s)| (n.as_str(), s)).collect();
    let data = StepData::from_bodies(&name, &refs)?;
    Ok(LinkedDesign {
        name,
        version,
        data,
        bodies: solids.len(),
    })
}

/// Insert `design` (read from `path`) as a new linked component inside `parent`.
pub fn insert(
    doc: &mut Document,
    parent: ComponentId,
    path: &Path,
    design: &LinkedDesign,
) -> Result<ComponentId, ModelError> {
    doc.transaction("Insert design", |doc| {
        let (component, _) = doc.add_component(parent, &design.name)?;
        doc.set_component_link(
            component,
            Some(DesignLink {
                path: path.to_string_lossy().into_owned(),
                version: design.version.clone(),
            }),
        )?;
        doc.add_feature(Feature {
            name: String::new(),
            component,
            kind: FeatureKind::Import(ImportFeature {
                source: file_name(path),
                payload: ImportPayload::Step(design.data.clone()),
            }),
        })?;
        Ok(component)
    })
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The linked components of `doc`, with their links.
pub fn links(doc: &Document) -> Vec<(ComponentId, DesignLink)> {
    doc.components()
        .iter()
        .filter_map(|c| c.link.clone().map(|l| (c.id, l)))
        .collect()
}

/// The Import feature holding a linked component's bodies.
fn import_feature(doc: &Document, component: ComponentId) -> Option<FeatureId> {
    doc.timeline().iter().copied().find(|&id| {
        doc.feature(id).is_some_and(|n| {
            n.feature.component == component && matches!(n.feature.kind, FeatureKind::Import(_))
        })
    })
}

/// Replace a linked component's bodies with `design` and record its version.
pub fn update(
    doc: &mut Document,
    component: ComponentId,
    design: &LinkedDesign,
) -> Result<(), ModelError> {
    let mut link = doc
        .components()
        .get(component)
        .and_then(|c| c.link.clone())
        .ok_or_else(|| ModelError::Invalid("the component is not linked".into()))?;
    let feature = import_feature(doc, component)
        .ok_or_else(|| ModelError::Invalid("the linked bodies are missing".into()))?;
    let mut f = doc
        .feature(feature)
        .map(|n| n.feature.clone())
        .ok_or_else(|| ModelError::Invalid("the linked bodies are missing".into()))?;
    if let FeatureKind::Import(i) = &mut f.kind {
        i.payload = ImportPayload::Step(design.data.clone());
    }
    link.version = design.version.clone();
    doc.transaction("Update linked design", |doc| {
        doc.update_feature(feature, f)?;
        doc.set_component_link(component, Some(link))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_io::native::{self, NativeFile};

    fn save(doc: &Document, path: &Path) {
        native::save(path, &NativeFile::new(doc)).unwrap();
    }

    #[test]
    fn a_linked_design_inserts_and_updates() {
        let dir = std::env::temp_dir().join(format!("c360-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Bracket.c360");
        // The source: the 40 × 20 × 10 mm box.
        let mut source = crate::shell::tests::box_document();
        save(&source, &path);

        let mut doc = Document::new();
        let root = doc.root_component();
        let design = read_design(&path).unwrap();
        assert_eq!((design.name.as_str(), design.bodies), ("Bracket", 1));
        let component = insert(&mut doc, root, &path, &design).unwrap();
        let regen = c360_model::regenerate(&doc, &RustKernel);
        assert_eq!(regen.bodies.len(), 1);
        assert_eq!(regen.bodies[0].component, component);
        let size = |r: &c360_model::Regeneration| {
            let b = r.bodies[0].solid.bounding_box();
            b.max - b.min
        };
        let before = size(&regen);
        assert_eq!(links(&doc).len(), 1);
        assert_eq!(version_of(&path).unwrap(), links(&doc)[0].1.version);

        // Make the source taller: its version changes and updating picks up the change.
        let extrude = *source.timeline().last().unwrap();
        let FeatureKind::Extrude(e) = &source.feature(extrude).unwrap().feature.kind else {
            panic!("box is an extrude");
        };
        let c360_model::feature::ExtrudeExtent::Distance { distance } = e.extent.clone() else {
            panic!("distance extent");
        };
        source.set_parameter_expression(distance, "25 mm").unwrap();
        save(&source, &path);
        let newer = version_of(&path).unwrap();
        assert_ne!(newer, links(&doc)[0].1.version);
        update(&mut doc, component, &read_design(&path).unwrap()).unwrap();
        assert_eq!(links(&doc)[0].1.version, newer);
        let after = size(&c360_model::regenerate(&doc, &RustKernel));
        assert!((after - before).norm() > 14.9, "{before:?} → {after:?}");
        // One undo step goes back to the old bodies and version.
        doc.undo().unwrap();
        assert_eq!(size(&c360_model::regenerate(&doc, &RustKernel)), before);
        assert_ne!(links(&doc)[0].1.version, newer);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
