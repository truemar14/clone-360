//! Bill of materials: one row per component placed in the design, with how many copies
//! there are, the material of its bodies and its mass.

use std::collections::BTreeMap;

use c360_core_math::Tolerance;
use c360_kernel::ModelingKernel;

use crate::document::Document;
use crate::ids::ComponentId;
use crate::material;
use crate::regen::Regeneration;

/// Shown in the material column when a component's bodies have different materials.
pub const MIXED: &str = "Mixed";

/// One line of the bill of materials.
#[derive(Debug, Clone, PartialEq)]
pub struct BomRow {
    /// The component.
    pub component: ComponentId,
    /// Its name.
    pub name: String,
    /// Its part number (may be empty).
    pub part_number: String,
    /// How many copies are placed in the design.
    pub quantity: usize,
    /// The material of its bodies: one name, [`MIXED`], or empty without bodies.
    pub material: String,
    /// Volume of one copy's own bodies (mm³).
    pub volume: f64,
    /// Mass of one copy's own bodies (g).
    pub mass: f64,
    /// Bodies whose volume could not be computed (left out of the mass).
    pub failed: usize,
}

impl BomRow {
    /// Mass of every copy together (g).
    pub fn total_mass(&self) -> f64 {
        self.mass * self.quantity as f64
    }
}

/// The bill of materials of the regenerated design, in browser order. The root component
/// is listed only when it has bodies of its own; components with neither bodies nor
/// copies are left out.
pub fn bill_of_materials(
    doc: &Document,
    regen: &Regeneration,
    kernel: &dyn ModelingKernel,
) -> Vec<BomRow> {
    let root = doc.root_component();
    let mut order: Vec<ComponentId> = Vec::new();
    let mut quantity: BTreeMap<ComponentId, usize> = BTreeMap::new();
    for i in &regen.instances {
        let n = quantity.entry(i.component).or_insert(0);
        if *n == 0 {
            order.push(i.component);
        }
        *n += 1;
    }
    let mut rows = Vec::new();
    for component in order {
        let Some(def) = doc.components().get(component) else {
            continue;
        };
        let mut volume = 0.0;
        let mut mass = 0.0;
        let mut failed = 0;
        let mut materials: Vec<&str> = Vec::new();
        let mut add = |v: f64, m: &'static material::Material| {
            volume += v;
            // mm³ × g/cm³ = 1e-3 g
            mass += v * m.density / 1000.0;
            if !materials.contains(&m.name) {
                materials.push(m.name);
            }
        };
        for body in regen.bodies.iter().filter(|b| b.component == component) {
            let m = material::of_body(doc, body.id, component);
            match kernel.mass_properties(&body.solid, Tolerance::DEFAULT) {
                Ok(p) => add(p.volume.abs(), m),
                Err(_) => failed += 1,
            }
        }
        for body in regen.meshes.iter().filter(|b| b.component == component) {
            let m = material::of_body(doc, body.id, component);
            add(mesh_volume(&body.mesh).abs(), m);
        }
        let has_bodies = !materials.is_empty() || failed > 0;
        if component == root && !has_bodies {
            continue;
        }
        rows.push(BomRow {
            component,
            name: def.name.clone(),
            part_number: def.part_number.clone(),
            quantity: quantity[&component],
            material: match materials[..] {
                [] => String::new(),
                [one] => one.to_owned(),
                _ => MIXED.to_owned(),
            },
            volume,
            mass,
            failed,
        });
    }
    rows
}

/// Enclosed volume of a closed triangle mesh (signed; positive for outward normals).
fn mesh_volume(mesh: &crate::import::MeshData) -> f64 {
    (0..mesh.triangles.len())
        .map(|i| {
            let [a, b, c] = mesh.triangle(i);
            let cross = [
                b[1] * c[2] - b[2] * c[1],
                b[2] * c[0] - b[0] * c[2],
                b[0] * c[1] - b[1] * c[0],
            ];
            (a[0] * cross[0] + a[1] * cross[1] + a[2] * cross[2]) / 6.0
        })
        .sum()
}

/// The bill of materials as CSV (RFC 4180, comma separated, CRLF line ends), masses in
/// grams and volumes in mm³.
pub fn to_csv(rows: &[BomRow]) -> String {
    let mut out = String::from(
        "Item,Part Number,Name,Quantity,Material,Volume (mm3),Mass (g),Total Mass (g)\r\n",
    );
    for (i, r) in rows.iter().enumerate() {
        let fields = [
            (i + 1).to_string(),
            field(&r.part_number),
            field(&r.name),
            r.quantity.to_string(),
            field(&r.material),
            format!("{:.3}", r.volume),
            format!("{:.3}", r.mass),
            format!("{:.3}", r.total_mass()),
        ];
        out.push_str(&fields.join(","));
        out.push_str("\r\n");
    }
    out
}

/// A CSV field, quoted when it holds a comma, quote or line break. A leading `=`, `+`,
/// `-` or `@` is prefixed with `'` so spreadsheets do not run it as a formula.
fn field(text: &str) -> String {
    let text = if text.starts_with(['=', '+', '-', '@']) {
        format!("'{text}")
    } else {
        text.to_owned()
    };
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_quoted_and_formulas_defused() {
        assert_eq!(field("Bracket"), "Bracket");
        assert_eq!(field("Bolt, M6"), "\"Bolt, M6\"");
        assert_eq!(field("6\" pipe"), "\"6\"\" pipe\"");
        assert_eq!(field("=1+1"), "'=1+1");
    }

    #[test]
    fn csv_has_a_header_and_one_line_per_row() {
        let rows = [BomRow {
            component: ComponentId(3),
            name: "Pin".into(),
            part_number: "P-001".into(),
            quantity: 4,
            material: "Steel".into(),
            volume: 1000.0,
            mass: 7.85,
            failed: 0,
        }];
        let csv = to_csv(&rows);
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], "1,P-001,Pin,4,Steel,1000.000,7.850,31.400");
        assert_eq!(lines[2], "");
    }
}
