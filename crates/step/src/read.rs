//! STEP entities → [`BrepExchange`].
//!
//! Reads AP203, AP214 and AP242 files: units, analytic and B-spline curves and surfaces,
//! B-rep topology (manifold solids, solids with voids, faceted breps, shell-based surface
//! models), product structure, assemblies placed by `NEXT_ASSEMBLY_USAGE_OCCURRENCE` or
//! `MAPPED_ITEM`, and surface colours. Entities outside that subset are skipped with a
//! warning; the topology around an unsupported curve or surface is kept so the caller can
//! report exactly which faces could not be imported.
//!
//! P-curves are not read: edges are defined by their 3D curves and vertices, and the
//! topology conversion computes parameter-space curves itself.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;

use c360_core_math::{Point3, Rigid3, Vector3};

use crate::StepError;
use crate::brep::*;
use crate::p21::{self, Exchange, Instance, Param, Record};

/// What [`read_step`] returns.
#[derive(Debug, Clone, Default)]
pub struct ReadResult {
    /// The geometry, products and assembly structure, in millimetres.
    pub brep: BrepExchange,
    /// A name for the whole model: the root product's name, else the header file name.
    pub name: String,
    /// Millimetres per unit of the file's (first) length unit.
    pub length_unit_mm: Option<f64>,
    /// Schemas named in the header, e.g. `AUTOMOTIVE_DESIGN`.
    pub schemas: Vec<String>,
    /// Non-fatal problems: skipped or unsupported entities.
    pub warnings: Vec<String>,
}

/// Parse STEP text and map it to a [`BrepExchange`].
pub fn read_step(src: &mut dyn BufRead) -> Result<ReadResult, StepError> {
    let ex = p21::parse(src)?;
    from_exchange(&ex)
}

/// Map already-parsed Part 21 instances to a [`BrepExchange`].
pub fn from_exchange(ex: &Exchange) -> Result<ReadResult, StepError> {
    let mut r = Reader::new(ex);
    r.run()?;
    let name = r
        .out
        .root_products()
        .first()
        .map(|p| r.out.products[p.index()].name.clone())
        .filter(|n| !n.is_empty())
        .or_else(|| ex.file_name().map(str::to_string))
        .unwrap_or_default();
    let mut warnings: Vec<String> = Vec::new();
    for (w, n) in r.warning_counts {
        if n > 1 {
            warnings.push(format!("{w} ({n} times)"));
        } else {
            warnings.push(w);
        }
    }
    Ok(ReadResult {
        brep: r.out,
        name,
        length_unit_mm: r.first_unit,
        schemas: ex.schemas(),
        warnings,
    })
}

type Res<T> = Result<T, StepError>;

fn invalid(msg: impl Into<String>) -> StepError {
    StepError::Invalid(msg.into())
}

struct Reader<'a> {
    ex: &'a Exchange,
    out: BrepExchange,
    /// Millimetres per file length unit in the representation being read.
    scale: f64,
    /// Radians per file angle unit.
    angle: f64,
    first_unit: Option<f64>,
    curves: HashMap<u64, CurveId>,
    surfaces: HashMap<u64, SurfaceId>,
    vertices: HashMap<u64, VertexId>,
    points: HashMap<u64, VertexId>,
    edges: HashMap<u64, EdgeId>,
    faces: HashMap<u64, FaceId>,
    shells: HashMap<(u64, bool), ShellId>,
    /// Every face and shell read for each STEP id, in any units: the caches above are
    /// cleared when units change, but colours are matched after everything is read.
    styled_faces: HashMap<u64, Vec<FaceId>>,
    styled_shells: HashMap<u64, Vec<ShellId>>,
    /// Straight poly-loop edges by their (smaller, larger) vertex pair.
    poly_edges: HashMap<(VertexId, VertexId), EdgeId>,
    solids: HashMap<u64, SolidId>,
    products: HashMap<u64, ProductId>,
    /// Representation id → the product definition it describes.
    rep_owner: HashMap<u64, u64>,
    /// Warnings in first-seen order with counts.
    warning_counts: Vec<(String, usize)>,
}

impl<'a> Reader<'a> {
    fn new(ex: &'a Exchange) -> Self {
        Self {
            ex,
            out: BrepExchange::default(),
            scale: 1.0,
            angle: 1.0,
            first_unit: None,
            curves: HashMap::new(),
            surfaces: HashMap::new(),
            vertices: HashMap::new(),
            points: HashMap::new(),
            edges: HashMap::new(),
            faces: HashMap::new(),
            shells: HashMap::new(),
            styled_faces: HashMap::new(),
            styled_shells: HashMap::new(),
            poly_edges: HashMap::new(),
            solids: HashMap::new(),
            products: HashMap::new(),
            rep_owner: HashMap::new(),
            warning_counts: Vec::new(),
        }
    }

    fn warn(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if let Some(e) = self.warning_counts.iter_mut().find(|(m, _)| *m == msg) {
            e.1 += 1;
        } else {
            self.warning_counts.push((msg, 1));
        }
    }

    // ----- raw access ---------------------------------------------------------------

    fn inst(&self, id: u64) -> Res<&'a Instance> {
        self.ex
            .get(id)
            .ok_or_else(|| invalid(format!("reference to missing instance #{id}")))
    }

    /// The record of a simple instance, or the named leaf of a complex one.
    fn rec(&self, id: u64, name: &str) -> Res<&'a Record> {
        self.inst(id)?.record(name).ok_or_else(|| {
            invalid(format!(
                "#{id} is {} where {name} was expected",
                self.ex
                    .get(id)
                    .map(Instance::type_label)
                    .unwrap_or_default()
            ))
        })
    }

    /// The record of a simple instance, whatever its type.
    fn simple(&self, id: u64) -> Res<&'a Record> {
        match self.inst(id)? {
            Instance::Simple(r) => Ok(r),
            Instance::Complex(_) => Err(invalid(format!("#{id} is a complex instance"))),
        }
    }

    fn type_label(&self, id: u64) -> String {
        self.ex
            .get(id)
            .map(Instance::type_label)
            .unwrap_or_else(|| "missing".into())
    }

    // ----- driver -------------------------------------------------------------------

    fn run(&mut self) -> Res<()> {
        self.read_products()?;
        if self.out.solids.is_empty() {
            self.read_loose_solids()?;
        }
        self.read_assemblies()?;
        self.read_colors();
        if self.out.solids.is_empty() {
            return Err(invalid(
                "the file contains no solids or surface models this importer can read",
            ));
        }
        self.out.validate().map_err(invalid)?;
        Ok(())
    }

    /// Products from `SHAPE_DEFINITION_REPRESENTATION`s, and the solids in their
    /// representations.
    fn read_products(&mut self) -> Res<()> {
        let ex = self.ex;
        // Plain shape-representation relationships link a product's representation to the
        // one holding its geometry.
        let mut related: HashMap<u64, Vec<u64>> = HashMap::new();
        for id in ex.ids_of("SHAPE_REPRESENTATION_RELATIONSHIP") {
            let r = self.simple(id)?;
            if let (Some(a), Some(b)) = (
                r.params.get(2).and_then(Param::as_ref_id),
                r.params.get(3).and_then(Param::as_ref_id),
            ) {
                related.entry(a).or_default().push(b);
                related.entry(b).or_default().push(a);
            }
        }
        let mut pd_reps: Vec<(u64, u64)> = Vec::new();
        for id in ex.ids_of("SHAPE_DEFINITION_REPRESENTATION") {
            let r = self.simple(id)?;
            let (Some(pds), Some(rep)) = (
                r.params.first().and_then(Param::as_ref_id),
                r.params.get(1).and_then(Param::as_ref_id),
            ) else {
                continue;
            };
            let Ok(def) = self.rec(pds, "PRODUCT_DEFINITION_SHAPE") else {
                continue;
            };
            let Some(pd) = def.params.get(2).and_then(Param::as_ref_id) else {
                continue;
            };
            if self.inst(pd)?.is("PRODUCT_DEFINITION")
                || self
                    .inst(pd)?
                    .simple_name()
                    .is_some_and(|n| n.starts_with("PRODUCT_DEFINITION"))
            {
                pd_reps.push((pd, rep));
            }
        }
        for &(pd, rep) in &pd_reps {
            self.product(pd)?;
            // Every representation reachable through plain relationships belongs to it.
            let mut stack = vec![rep];
            let mut seen = HashSet::new();
            while let Some(r) = stack.pop() {
                if !seen.insert(r) {
                    continue;
                }
                self.rep_owner.entry(r).or_insert(pd);
                if let Some(next) = related.get(&r) {
                    stack.extend(next.iter().copied());
                }
            }
        }
        // Read the solids of each representation in file order of the SDRs.
        let mut reps: Vec<(u64, u64)> = self.rep_owner.iter().map(|(r, pd)| (*r, *pd)).collect();
        reps.sort_unstable();
        for (rep, pd) in reps {
            let product = self.products[&pd];
            let solids = self.rep_solids(rep)?;
            for s in solids {
                let p = &mut self.out.products[product.index()];
                if !p.solids.contains(&s) {
                    p.solids.push(s);
                }
            }
        }
        Ok(())
    }

    /// The product for a `PRODUCT_DEFINITION`, created on first use.
    fn product(&mut self, pd: u64) -> Res<ProductId> {
        if let Some(p) = self.products.get(&pd) {
            return Ok(*p);
        }
        let pdr = self.simple(pd)?;
        let mut product = Product::default();
        if let Some(form) = pdr.params.get(2).and_then(Param::as_ref_id)
            && let Ok(formr) = self.simple(form)
            && let Some(prod) = formr.params.get(2).and_then(Param::as_ref_id)
            && let Ok(prodr) = self.rec(prod, "PRODUCT")
        {
            let s = |i: usize| {
                prodr
                    .params
                    .get(i)
                    .and_then(Param::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            product.id = s(0);
            product.name = s(1);
            product.description = s(2);
            if product.name.is_empty() {
                product.name = product.id.clone();
            }
        }
        let id = self.out.add_product(product);
        self.products.insert(pd, id);
        Ok(id)
    }

    /// Set the unit scales from a representation's context.
    fn enter_rep(&mut self, rep: u64) -> Res<()> {
        let (scale, angle) = self.rep_units(rep);
        if self.first_unit.is_none() {
            self.first_unit = Some(scale);
        }
        if scale != self.scale || angle != self.angle {
            // Cached geometry was read with other units.
            self.curves.clear();
            self.surfaces.clear();
            self.vertices.clear();
            self.points.clear();
            self.edges.clear();
            self.faces.clear();
            self.shells.clear();
            self.scale = scale;
            self.angle = angle;
        }
        Ok(())
    }

    /// The solids among a representation's items.
    fn rep_solids(&mut self, rep: u64) -> Res<Vec<SolidId>> {
        let Instance::Simple(r) = self.inst(rep)? else {
            return Ok(Vec::new());
        };
        let Some(items) = r.params.get(1).and_then(Param::as_list) else {
            return Ok(Vec::new());
        };
        let items: Vec<u64> = items.iter().filter_map(Param::as_ref_id).collect();
        self.enter_rep(rep)?;
        let mut out = Vec::new();
        for item in items {
            if let Some(s) = self.solid_item(item)? {
                out.push(s);
            }
        }
        Ok(out)
    }

    /// `(mm per length unit, rad per angle unit)` of a representation's context.
    fn rep_units(&mut self, rep: u64) -> (f64, f64) {
        let mut length = None;
        let mut angle = None;
        let ctx = self
            .inst(rep)
            .ok()
            .and_then(|i| match i {
                Instance::Simple(r) => r.params.get(2).and_then(Param::as_ref_id),
                Instance::Complex(rs) => rs
                    .iter()
                    .find(|r| r.name == "REPRESENTATION")
                    .and_then(|r| r.params.get(2).and_then(Param::as_ref_id)),
            })
            .and_then(|c| self.ex.get(c));
        if let Some(units) = ctx
            .and_then(|c| c.record("GLOBAL_UNIT_ASSIGNED_CONTEXT"))
            .and_then(|r| r.params.first())
            .and_then(Param::as_list)
        {
            for u in units.iter().filter_map(Param::as_ref_id) {
                let Some(inst) = self.ex.get(u) else { continue };
                if inst.is("LENGTH_UNIT") {
                    length = self.unit_factor(u, "METRE", 1000.0, 0);
                } else if inst.is("PLANE_ANGLE_UNIT") {
                    angle = self.unit_factor(u, "RADIAN", 1.0, 0);
                }
            }
        }
        let length = length.unwrap_or_else(|| {
            self.warn("a representation has no length unit; assuming millimetres");
            1.0
        });
        (length, angle.unwrap_or(1.0))
    }

    /// Size of a unit in internal units (mm or rad): SI units with a prefix, or
    /// conversion-based units such as inch and degree.
    fn unit_factor(&self, u: u64, si_name: &str, si_size: f64, depth: usize) -> Option<f64> {
        if depth > 8 {
            return None;
        }
        let inst = self.ex.get(u)?;
        if let Some(si) = inst.record("SI_UNIT") {
            let name = si.params.get(1).and_then(Param::as_enum)?;
            if name != si_name {
                return None;
            }
            let prefix = match si.params.first().and_then(Param::as_enum) {
                None => 1.0,
                Some(p) => si_prefix(p)?,
            };
            return Some(si_size * prefix);
        }
        if let Some(cb) = inst.record("CONVERSION_BASED_UNIT") {
            let m = cb.params.get(1).and_then(Param::as_ref_id)?;
            let mr = match self.ex.get(m)? {
                Instance::Simple(r) => r,
                Instance::Complex(rs) => rs.iter().find(|r| r.name == "MEASURE_WITH_UNIT")?,
            };
            let value = mr.params.first().and_then(Param::as_real)?;
            let base = mr.params.get(1).and_then(Param::as_ref_id)?;
            return Some(value * self.unit_factor(base, si_name, si_size, depth + 1)?);
        }
        None
    }

    /// Solids in the file that no product claims (files without product structure).
    fn read_loose_solids(&mut self) -> Res<()> {
        let ex = self.ex;
        // Use the units of the first representation that holds a solid.
        let mut found: Vec<(u64, u64)> = Vec::new();
        for &id in &ex.order {
            if let Some(Instance::Simple(r)) = ex.get(id)
                && let Some(items) = r.params.get(1).and_then(Param::as_list)
                && r.params.len() == 3
                && r.name.ends_with("REPRESENTATION")
            {
                for item in items.iter().filter_map(Param::as_ref_id) {
                    found.push((id, item));
                }
            }
        }
        let mut solids = Vec::new();
        for (rep, item) in found {
            if !is_solid_item(ex.get(item)) {
                continue;
            }
            self.enter_rep(rep)?;
            if let Some(s) = self.solid_item(item)?
                && !solids.contains(&s)
            {
                solids.push(s);
            }
        }
        if solids.is_empty() {
            for &id in &ex.order {
                if is_solid_item(ex.get(id))
                    && let Some(s) = self.solid_item(id)?
                {
                    solids.push(s);
                }
            }
        }
        if !solids.is_empty() {
            let name = ex.file_name().unwrap_or_default().to_string();
            self.out.add_product(Product {
                id: name.clone(),
                name,
                description: String::new(),
                solids,
            });
        }
        Ok(())
    }

    // ----- assemblies ---------------------------------------------------------------

    fn read_assemblies(&mut self) -> Res<()> {
        let ex = self.ex;
        // product_definition_shape (of an occurrence) → representation relationship.
        let mut placements: HashMap<u64, u64> = HashMap::new();
        for id in ex.ids_of("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
            let r = self.simple(id)?;
            if let (Some(rel), Some(pds)) = (
                r.params.first().and_then(Param::as_ref_id),
                r.params.get(1).and_then(Param::as_ref_id),
            ) {
                placements.insert(pds, rel);
            }
        }
        let mut nauo_shape: HashMap<u64, u64> = HashMap::new();
        for id in ex.ids_of("PRODUCT_DEFINITION_SHAPE") {
            if let Some(def) = self.simple(id)?.params.get(2).and_then(Param::as_ref_id) {
                nauo_shape.insert(def, id);
            }
        }
        for id in ex.ids_of("NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
            let r = self.simple(id)?;
            let (Some(parent), Some(child)) = (
                r.params.get(3).and_then(Param::as_ref_id),
                r.params.get(4).and_then(Param::as_ref_id),
            ) else {
                continue;
            };
            let name = r
                .params
                .get(1)
                .and_then(Param::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| r.params.first().and_then(Param::as_str))
                .unwrap_or_default()
                .to_string();
            let (pp, cp) = (self.product(parent)?, self.product(child)?);
            let placement = match nauo_shape.get(&id).and_then(|s| placements.get(s)) {
                Some(&rel) => self.relationship_placement(rel, child).unwrap_or_else(|e| {
                    self.warn(format!("assembly placement: {e}"));
                    Rigid3::identity()
                }),
                None => Rigid3::identity(),
            };
            self.out.occurrences.push(Occurrence {
                parent: pp,
                child: cp,
                placement,
                name,
            });
        }
        // Older files place components with MAPPED_ITEMs inside the parent representation.
        let mapped: Vec<u64> = ex.ids_of("MAPPED_ITEM").collect();
        // Which representation lists each mapped item (built once: files can be large).
        let mut item_owner: HashMap<u64, u64> = HashMap::new();
        if !mapped.is_empty() {
            let wanted: std::collections::HashSet<u64> = mapped.iter().copied().collect();
            for &rep in &ex.order {
                let Some(Instance::Simple(r)) = ex.get(rep) else {
                    continue;
                };
                if !r.name.contains("REPRESENTATION") {
                    continue;
                }
                for item in r
                    .params
                    .get(1)
                    .and_then(Param::as_list)
                    .into_iter()
                    .flatten()
                    .filter_map(Param::as_ref_id)
                {
                    if wanted.contains(&item) {
                        item_owner.entry(item).or_insert(rep);
                    }
                }
            }
        }
        for id in mapped {
            let owner_rep = item_owner.get(&id).copied();
            let r = self.simple(id)?;
            let (Some(map), Some(target)) = (
                r.params.get(1).and_then(Param::as_ref_id),
                r.params.get(2).and_then(Param::as_ref_id),
            ) else {
                continue;
            };
            let mr = self.rec(map, "REPRESENTATION_MAP")?;
            let (Some(origin), Some(child_rep)) = (
                mr.params.first().and_then(Param::as_ref_id),
                mr.params.get(1).and_then(Param::as_ref_id),
            ) else {
                continue;
            };
            let Some(parent_pd) = owner_rep.and_then(|r| self.rep_owner.get(&r).copied()) else {
                self.warn("MAPPED_ITEM outside any product skipped");
                continue;
            };
            let child = match self.rep_owner.get(&child_rep) {
                Some(&pd) => self.products[&pd],
                None => {
                    let solids = self.rep_solids(child_rep)?;
                    let name = self
                        .simple(child_rep)?
                        .params
                        .first()
                        .and_then(Param::as_str)
                        .unwrap_or_default()
                        .to_string();
                    self.out.add_product(Product {
                        id: name.clone(),
                        name,
                        description: String::new(),
                        solids,
                    })
                }
            };
            // The mapping origin is in the mapped representation's units, the target in
            // the owner's.
            self.enter_rep(child_rep)?;
            let t_origin = self.transform_item(origin)?;
            if let Some(rep) = owner_rep {
                self.enter_rep(rep)?;
            }
            let t_target = self.transform_item(target)?;
            self.out.occurrences.push(Occurrence {
                parent: self.products[&parent_pd],
                child,
                placement: t_target * t_origin.inverse(),
                name: r
                    .params
                    .first()
                    .and_then(Param::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
        Ok(())
    }

    /// The child-to-parent placement of a representation relationship with
    /// transformation.
    fn relationship_placement(&mut self, rel: u64, child_pd: u64) -> Res<Rigid3> {
        let inst = self.inst(rel)?;
        let rr = inst
            .record("REPRESENTATION_RELATIONSHIP")
            .ok_or_else(|| invalid(format!("#{rel} is not a representation relationship")))?;
        let rt = inst
            .record("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")
            .ok_or_else(|| invalid(format!("#{rel} has no transformation")))?;
        let rep1 = rr.params.get(2).and_then(Param::as_ref_id);
        let rep2 = rr.params.get(3).and_then(Param::as_ref_id);
        let op = rt
            .params
            .first()
            .and_then(Param::as_ref_id)
            .ok_or_else(|| invalid("missing transformation operator"))?;
        // Placements are in the parent's units.
        let child_is_rep1 = rep1.is_some_and(|r| self.rep_owner.get(&r) == Some(&child_pd))
            || rep2.is_none_or(|r| self.rep_owner.get(&r) != Some(&child_pd));
        let parent_rep = if child_is_rep1 { rep2 } else { rep1 };
        if let Some(rep) = parent_rep {
            self.enter_rep(rep)?;
        }
        let t = if let Ok(idt) = self.rec(op, "ITEM_DEFINED_TRANSFORMATION") {
            let (Some(a), Some(b)) = (
                idt.params.get(2).and_then(Param::as_ref_id),
                idt.params.get(3).and_then(Param::as_ref_id),
            ) else {
                return Err(invalid("incomplete ITEM_DEFINED_TRANSFORMATION"));
            };
            // Each item is in the units of its own representation (rep_1, rep_2).
            if let Some(r) = rep1 {
                self.enter_rep(r)?;
            }
            let ta = self.transform_item(a)?;
            if let Some(r) = rep2 {
                self.enter_rep(r)?;
            }
            let tb = self.transform_item(b)?;
            tb * ta.inverse()
        } else {
            self.transform_item(op)?
        };
        Ok(if child_is_rep1 { t } else { t.inverse() })
    }

    /// A placement or Cartesian transformation operator as a rigid transform (scaling and
    /// mirroring are dropped with a warning).
    fn transform_item(&mut self, id: u64) -> Res<Rigid3> {
        let inst = self.inst(id)?;
        if inst.is("AXIS2_PLACEMENT_3D") {
            return Ok(self.axis2(id)?.to_rigid());
        }
        if let Some(r) = inst
            .record("CARTESIAN_TRANSFORMATION_OPERATOR_3D")
            .or_else(|| inst.record("CARTESIAN_TRANSFORMATION_OPERATOR"))
        {
            // Simple form: (name, description, axis1, axis2, local_origin, scale, axis3).
            // In a complex instance the leaf holds (axis1, axis2, origin, scale) and the
            // 3D leaf holds (axis3).
            let (a1, a2, o, sc, a3) = if r.params.len() >= 7 {
                (
                    r.params.get(2),
                    r.params.get(3),
                    r.params.get(4),
                    r.params.get(5),
                    r.params.get(6),
                )
            } else {
                let a3 = inst
                    .record("CARTESIAN_TRANSFORMATION_OPERATOR_3D")
                    .and_then(|r3| r3.params.first());
                (
                    r.params.first(),
                    r.params.get(1),
                    r.params.get(2),
                    r.params.get(3),
                    a3,
                )
            };
            let dir = |p: Option<&Param>, this: &Self| -> Option<Vector3> {
                p.and_then(Param::as_ref_id)
                    .and_then(|d| this.direction(d).ok())
            };
            let origin = o
                .and_then(Param::as_ref_id)
                .map(|p| self.point(p))
                .transpose()?
                .unwrap_or_else(Point3::origin);
            let x = dir(a1, self).unwrap_or_else(Vector3::x);
            let z = dir(a3, self)
                .or_else(|| dir(a2, self).map(|y| x.cross(&y)))
                .unwrap_or_else(Vector3::z);
            if sc
                .and_then(Param::as_real)
                .is_some_and(|s| (s - 1.0).abs() > 1e-9)
            {
                self.warn("scaled assembly transformations are not supported; scale ignored");
            }
            let f = Frame::new(origin, z, Some(x))
                .ok_or_else(|| invalid(format!("degenerate transformation #{id}")))?;
            return Ok(f.to_rigid());
        }
        Err(invalid(format!(
            "#{id} ({}) is not a placement",
            self.type_label(id)
        )))
    }

    // ----- colours ------------------------------------------------------------------

    fn read_colors(&mut self) {
        let ex = self.ex;
        let mut shell_owner: HashMap<ShellId, SolidId> = HashMap::new();
        for (i, s) in self.out.solids.iter().enumerate() {
            let shells: Vec<ShellId> = match &s.kind {
                SolidKind::Manifold { outer, .. } => vec![*outer],
                SolidKind::Surfaces { shells } => shells.clone(),
            };
            for sh in shells {
                shell_owner.insert(sh, SolidId(i as u32));
            }
        }
        let styled: Vec<u64> = ex
            .ids_of("STYLED_ITEM")
            .chain(ex.ids_of("OVER_RIDING_STYLED_ITEM"))
            .collect();
        for id in styled {
            let Ok(r) = self.simple(id) else { continue };
            let (Some(styles), Some(item)) = (
                r.params.get(1).and_then(Param::as_list),
                r.params.get(2).and_then(Param::as_ref_id),
            ) else {
                continue;
            };
            let Some(color) = styles
                .iter()
                .filter_map(Param::as_ref_id)
                .find_map(|s| self.find_color(s, 0))
            else {
                continue;
            };
            if let Some(&s) = self.solids.get(&item) {
                self.out.solids[s.index()].color = Some(color);
            } else if let Some(faces) = self.styled_faces.get(&item) {
                for f in faces {
                    self.out.faces[f.index()].color = Some(color);
                }
            } else if let Some(shells) = self.styled_shells.get(&item) {
                for s in shells.iter().filter_map(|sh| shell_owner.get(sh)) {
                    self.out.solids[s.index()].color = Some(color);
                }
            }
        }
    }

    /// The surface colour below a presentation style, searching depth-first and skipping
    /// curve (edge) styles.
    fn find_color(&self, id: u64, depth: usize) -> Option<Rgb> {
        if depth > 10 {
            return None;
        }
        let inst = self.ex.get(id)?;
        if let Some(c) = inst.record("COLOUR_RGB") {
            let v = |i: usize| c.params.get(i).and_then(Param::as_real).unwrap_or(0.0);
            return Some([v(1), v(2), v(3)]);
        }
        if let Some(c) = inst.record("DRAUGHTING_PRE_DEFINED_COLOUR") {
            return predefined_color(c.params.first()?.as_str()?);
        }
        if inst.is("CURVE_STYLE") || inst.is("POINT_STYLE") {
            return None;
        }
        let Instance::Simple(r) = inst else {
            return None;
        };
        let mut refs = Vec::new();
        collect_refs(&r.params, &mut refs);
        refs.into_iter().find_map(|c| self.find_color(c, depth + 1))
    }

    // ----- geometry -----------------------------------------------------------------

    fn coords(&self, id: u64, name: &str) -> Res<Vec<f64>> {
        let r = self.rec(id, name)?;
        let l = r
            .params
            .get(1)
            .and_then(Param::as_list)
            .ok_or_else(|| invalid(format!("#{id}: {name} without coordinates")))?;
        l.iter()
            .map(|c| {
                c.as_real()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| invalid(format!("#{id}: bad coordinate")))
            })
            .collect()
    }

    fn point(&self, id: u64) -> Res<Point3> {
        let c = self.coords(id, "CARTESIAN_POINT")?;
        let g = |i: usize| c.get(i).copied().unwrap_or(0.0) * self.scale;
        Ok(Point3::new(g(0), g(1), g(2)))
    }

    fn direction(&self, id: u64) -> Res<Vector3> {
        let c = self.coords(id, "DIRECTION")?;
        let g = |i: usize| c.get(i).copied().unwrap_or(0.0);
        let v = Vector3::new(g(0), g(1), g(2));
        v.try_normalize(1e-300)
            .ok_or_else(|| invalid(format!("#{id}: zero direction")))
    }

    fn opt_direction(&self, p: Option<&Param>) -> Res<Option<Vector3>> {
        p.and_then(Param::as_ref_id)
            .map(|d| self.direction(d))
            .transpose()
    }

    /// `AXIS2_PLACEMENT_3D` (or `_2D`, as the XY plane).
    fn axis2(&self, id: u64) -> Res<Frame> {
        let inst = self.inst(id)?;
        if let Some(r) = inst.record("AXIS2_PLACEMENT_3D") {
            let origin = self.point(
                r.params
                    .get(1)
                    .and_then(Param::as_ref_id)
                    .ok_or_else(|| invalid(format!("#{id}: placement without location")))?,
            )?;
            let z = self
                .opt_direction(r.params.get(2))?
                .unwrap_or_else(Vector3::z);
            let x = self.opt_direction(r.params.get(3))?;
            return Frame::new(origin, z, x)
                .ok_or_else(|| invalid(format!("#{id}: degenerate placement")));
        }
        if let Some(r) = inst.record("AXIS2_PLACEMENT_2D") {
            let origin = self.point(
                r.params
                    .get(1)
                    .and_then(Param::as_ref_id)
                    .ok_or_else(|| invalid(format!("#{id}: placement without location")))?,
            )?;
            let x = self.opt_direction(r.params.get(2))?;
            return Frame::new(origin, Vector3::z(), x)
                .ok_or_else(|| invalid(format!("#{id}: degenerate placement")));
        }
        Err(invalid(format!(
            "#{id} ({}) is not an axis placement",
            self.type_label(id)
        )))
    }

    fn real(&self, r: &Record, i: usize, what: &str) -> Res<f64> {
        r.params
            .get(i)
            .and_then(Param::as_real)
            .filter(|v| v.is_finite())
            .ok_or_else(|| invalid(format!("{}: missing {what}", r.name)))
    }

    fn reference(&self, r: &Record, i: usize, what: &str) -> Res<u64> {
        r.params
            .get(i)
            .and_then(Param::as_ref_id)
            .ok_or_else(|| invalid(format!("{}: missing {what}", r.name)))
    }

    fn curve(&mut self, id: u64) -> Res<CurveId> {
        if let Some(c) = self.curves.get(&id) {
            return Ok(*c);
        }
        let c = self.read_curve(id, 0)?;
        let cid = self.out.add_curve(c);
        self.curves.insert(id, cid);
        Ok(cid)
    }

    fn read_curve(&mut self, id: u64, depth: usize) -> Res<Curve> {
        if depth > 8 {
            return Err(invalid(format!("#{id}: curve nesting too deep")));
        }
        let inst = self.inst(id)?;
        let Some(name) = inst.simple_name() else {
            if inst.is("B_SPLINE_CURVE") {
                return self.bspline_curve(id);
            }
            let label = inst.type_label();
            self.warn(format!("unsupported curve type {label}"));
            return Ok(Curve::Unsupported { type_name: label });
        };
        let r = self.simple(id)?;
        Ok(match name {
            "LINE" => {
                let origin = self.point(self.reference(r, 1, "point")?)?;
                let vr = self.rec(self.reference(r, 2, "vector")?, "VECTOR")?;
                let direction = self.direction(self.reference(vr, 1, "direction")?)?;
                Curve::Line { origin, direction }
            }
            "CIRCLE" => Curve::Circle {
                frame: self.axis2(self.reference(r, 1, "position")?)?,
                radius: self.real(r, 2, "radius")? * self.scale,
            },
            "ELLIPSE" => Curve::Ellipse {
                frame: self.axis2(self.reference(r, 1, "position")?)?,
                semi_axis_1: self.real(r, 2, "semi axis")? * self.scale,
                semi_axis_2: self.real(r, 3, "semi axis")? * self.scale,
            },
            "B_SPLINE_CURVE_WITH_KNOTS"
            | "BEZIER_CURVE"
            | "QUASI_UNIFORM_CURVE"
            | "UNIFORM_CURVE" => self.bspline_curve(id)?,
            "POLYLINE" => {
                let pts: Vec<Point3> = r
                    .params
                    .get(1)
                    .and_then(Param::as_list)
                    .ok_or_else(|| invalid(format!("#{id}: polyline without points")))?
                    .iter()
                    .filter_map(Param::as_ref_id)
                    .map(|p| self.point(p))
                    .collect::<Res<_>>()?;
                if pts.len() < 2 {
                    return Err(invalid(format!("#{id}: polyline with fewer than 2 points")));
                }
                let n = pts.len();
                let mut mults = vec![1u32; n];
                mults[0] = 2;
                mults[n - 1] = 2;
                Curve::BSpline(BSplineCurve {
                    degree: 1,
                    control_points: pts,
                    weights: Vec::new(),
                    knots: (0..n).map(|i| i as f64).collect(),
                    multiplicities: mults,
                    closed: false,
                })
            }
            "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" => {
                let c3 = self.reference(r, 1, "3D curve")?;
                self.read_curve(c3, depth + 1)?
            }
            "TRIMMED_CURVE" | "COMPOSITE_CURVE_SEGMENT" => {
                let basis = self.reference(r, 1, "basis curve")?;
                self.read_curve(basis, depth + 1)?
            }
            other => {
                self.warn(format!("unsupported curve type {other}"));
                Curve::Unsupported {
                    type_name: other.to_string(),
                }
            }
        })
    }

    /// Any B-spline curve form: simple `B_SPLINE_CURVE_WITH_KNOTS`, Bézier and uniform
    /// forms, and the complex rational form.
    fn bspline_curve(&mut self, id: u64) -> Res<Curve> {
        let inst = self.inst(id)?;
        let (base, knots_rec): (Vec<&Param>, Option<Vec<&Param>>) = match inst {
            Instance::Simple(r) => {
                // (name, degree, points, form, closed, self_intersect, [mults, knots, spec])
                let base = r.params.iter().skip(1).take(5).collect();
                let k = (r.name == "B_SPLINE_CURVE_WITH_KNOTS")
                    .then(|| r.params.iter().skip(6).collect());
                (base, k)
            }
            Instance::Complex(_) => {
                let b = self.rec(id, "B_SPLINE_CURVE")?;
                let k = inst
                    .record("B_SPLINE_CURVE_WITH_KNOTS")
                    .map(|k| k.params.iter().collect());
                (b.params.iter().collect(), k)
            }
        };
        let degree =
            base.first()
                .and_then(|p| p.as_int())
                .filter(|d| (1..=32).contains(d))
                .ok_or_else(|| invalid(format!("#{id}: bad B-spline degree")))? as u32;
        let pts: Vec<Point3> = base
            .get(1)
            .and_then(|p| p.as_list())
            .ok_or_else(|| invalid(format!("#{id}: no control points")))?
            .iter()
            .filter_map(Param::as_ref_id)
            .map(|p| self.point(p))
            .collect::<Res<_>>()?;
        let closed = base.get(3).and_then(|p| p.as_bool()).unwrap_or(false);
        let n = pts.len();
        if n < degree as usize + 1 {
            return Err(invalid(format!("#{id}: too few control points")));
        }
        let (knots, multiplicities) = match knots_rec {
            Some(k) => {
                let mults = int_list(k.first().copied())
                    .ok_or_else(|| invalid(format!("#{id}: bad knot multiplicities")))?;
                let knots = real_list(k.get(1).copied())
                    .ok_or_else(|| invalid(format!("#{id}: bad knots")))?;
                (knots, mults)
            }
            None => implicit_knots(inst, degree, n),
        };
        let weights = match inst.record("RATIONAL_B_SPLINE_CURVE") {
            Some(r) => {
                real_list(r.params.first()).ok_or_else(|| invalid(format!("#{id}: bad weights")))?
            }
            None => Vec::new(),
        };
        check_knots(id, &knots, &multiplicities, n, degree)?;
        if !weights.is_empty() && weights.len() != n {
            return Err(invalid(format!("#{id}: weight count mismatch")));
        }
        Ok(Curve::BSpline(BSplineCurve {
            degree,
            control_points: pts,
            weights,
            knots,
            multiplicities,
            closed,
        }))
    }

    fn surface(&mut self, id: u64) -> Res<SurfaceId> {
        if let Some(s) = self.surfaces.get(&id) {
            return Ok(*s);
        }
        let s = self.read_surface(id, 0)?;
        let sid = self.out.add_surface(s);
        self.surfaces.insert(id, sid);
        Ok(sid)
    }

    fn read_surface(&mut self, id: u64, depth: usize) -> Res<Surface> {
        if depth > 8 {
            return Err(invalid(format!("#{id}: surface nesting too deep")));
        }
        let inst = self.inst(id)?;
        let Some(name) = inst.simple_name() else {
            if inst.is("B_SPLINE_SURFACE") {
                return self.bspline_surface(id);
            }
            let label = inst.type_label();
            self.warn(format!("unsupported surface type {label}"));
            return Ok(Surface::Unsupported { type_name: label });
        };
        let r = self.simple(id)?;
        let frame = |this: &Self| this.axis2(this.reference(r, 1, "position")?);
        Ok(match name {
            "PLANE" => Surface::Plane {
                frame: frame(self)?,
            },
            "CYLINDRICAL_SURFACE" => Surface::Cylinder {
                frame: frame(self)?,
                radius: self.real(r, 2, "radius")? * self.scale,
            },
            "CONICAL_SURFACE" => Surface::Cone {
                frame: frame(self)?,
                radius: self.real(r, 2, "radius")? * self.scale,
                semi_angle: self.real(r, 3, "semi angle")? * self.angle,
            },
            "SPHERICAL_SURFACE" => Surface::Sphere {
                frame: frame(self)?,
                radius: self.real(r, 2, "radius")? * self.scale,
            },
            "TOROIDAL_SURFACE" | "DEGENERATE_TOROIDAL_SURFACE" => Surface::Torus {
                frame: frame(self)?,
                major_radius: self.real(r, 2, "major radius")? * self.scale,
                minor_radius: self.real(r, 3, "minor radius")? * self.scale,
            },
            "B_SPLINE_SURFACE_WITH_KNOTS"
            | "BEZIER_SURFACE"
            | "QUASI_UNIFORM_SURFACE"
            | "UNIFORM_SURFACE" => self.bspline_surface(id)?,
            "SURFACE_OF_LINEAR_EXTRUSION" => {
                let curve = self.curve(self.reference(r, 1, "swept curve")?)?;
                let vr = self.rec(self.reference(r, 2, "extrusion axis")?, "VECTOR")?;
                let direction = self.direction(self.reference(vr, 1, "direction")?)?;
                Surface::LinearExtrusion { curve, direction }
            }
            "SURFACE_OF_REVOLUTION" => {
                let curve = self.curve(self.reference(r, 1, "swept curve")?)?;
                let ar = self.rec(self.reference(r, 2, "axis")?, "AXIS1_PLACEMENT")?;
                let axis_origin = self.point(self.reference(ar, 1, "location")?)?;
                let axis_direction = self
                    .opt_direction(ar.params.get(2))?
                    .unwrap_or(Vector3::z());
                Surface::Revolution {
                    curve,
                    axis_origin,
                    axis_direction,
                }
            }
            "RECTANGULAR_TRIMMED_SURFACE" | "CURVE_BOUNDED_SURFACE" => {
                let basis = self.reference(r, 1, "basis surface")?;
                self.read_surface(basis, depth + 1)?
            }
            other => {
                self.warn(format!("unsupported surface type {other}"));
                Surface::Unsupported {
                    type_name: other.to_string(),
                }
            }
        })
    }

    fn bspline_surface(&mut self, id: u64) -> Res<Surface> {
        let inst = self.inst(id)?;
        let (base, knots_rec): (Vec<&Param>, Option<Vec<&Param>>) = match inst {
            Instance::Simple(r) => {
                // (name, u_deg, v_deg, points, form, u_closed, v_closed, self_int, [knots…])
                let base = r.params.iter().skip(1).take(7).collect();
                let k = (r.name == "B_SPLINE_SURFACE_WITH_KNOTS")
                    .then(|| r.params.iter().skip(8).collect());
                (base, k)
            }
            Instance::Complex(_) => {
                let b = self.rec(id, "B_SPLINE_SURFACE")?;
                let k = inst
                    .record("B_SPLINE_SURFACE_WITH_KNOTS")
                    .map(|k| k.params.iter().collect());
                (b.params.iter().collect(), k)
            }
        };
        let deg = |i: usize| {
            base.get(i)
                .and_then(|p| p.as_int())
                .filter(|d| (1..=32).contains(d))
                .map(|d| d as u32)
                .ok_or_else(|| invalid(format!("#{id}: bad B-spline degree")))
        };
        let (ud, vd) = (deg(0)?, deg(1)?);
        let rows = base
            .get(2)
            .and_then(|p| p.as_list())
            .ok_or_else(|| invalid(format!("#{id}: no control points")))?;
        let mut net: Vec<Vec<Point3>> = Vec::with_capacity(rows.len());
        for row in rows {
            let row = row
                .as_list()
                .ok_or_else(|| invalid(format!("#{id}: bad control net")))?;
            net.push(
                row.iter()
                    .filter_map(Param::as_ref_id)
                    .map(|p| self.point(p))
                    .collect::<Res<_>>()?,
            );
        }
        let (nu, nv) = (net.len(), net.first().map_or(0, Vec::len));
        if nu < ud as usize + 1 || nv < vd as usize + 1 || net.iter().any(|r| r.len() != nv) {
            return Err(invalid(format!(
                "#{id}: control net size does not fit degrees"
            )));
        }
        let u_closed = base.get(4).and_then(|p| p.as_bool()).unwrap_or(false);
        let v_closed = base.get(5).and_then(|p| p.as_bool()).unwrap_or(false);
        let (u_knots, u_mults, v_knots, v_mults) = match knots_rec {
            Some(k) => {
                let bad = || invalid(format!("#{id}: bad knots"));
                (
                    real_list(k.get(2).copied()).ok_or_else(bad)?,
                    int_list(k.first().copied()).ok_or_else(bad)?,
                    real_list(k.get(3).copied()).ok_or_else(bad)?,
                    int_list(k.get(1).copied()).ok_or_else(bad)?,
                )
            }
            None => {
                let (uk, um) = implicit_knots(inst, ud, nu);
                let (vk, vm) = implicit_knots(inst, vd, nv);
                (uk, um, vk, vm)
            }
        };
        check_knots(id, &u_knots, &u_mults, nu, ud)?;
        check_knots(id, &v_knots, &v_mults, nv, vd)?;
        let weights = match inst.record("RATIONAL_B_SPLINE_SURFACE") {
            Some(r) => {
                let rows = r
                    .params
                    .first()
                    .and_then(Param::as_list)
                    .ok_or_else(|| invalid(format!("#{id}: bad weights")))?;
                let w: Vec<Vec<f64>> = rows
                    .iter()
                    .map(|row| real_list(Some(row)))
                    .collect::<Option<_>>()
                    .ok_or_else(|| invalid(format!("#{id}: bad weights")))?;
                if w.len() != nu || w.iter().any(|r| r.len() != nv) {
                    return Err(invalid(format!("#{id}: weight net size mismatch")));
                }
                w
            }
            None => Vec::new(),
        };
        Ok(Surface::BSpline(BSplineSurface {
            u_degree: ud,
            v_degree: vd,
            control_points: net,
            weights,
            u_knots,
            u_multiplicities: u_mults,
            v_knots,
            v_multiplicities: v_mults,
            u_closed,
            v_closed,
        }))
    }

    // ----- topology -----------------------------------------------------------------

    fn vertex(&mut self, id: u64) -> Res<VertexId> {
        if let Some(v) = self.vertices.get(&id) {
            return Ok(*v);
        }
        let r = self.rec(id, "VERTEX_POINT")?;
        let p = self.point(self.reference(r, 1, "point")?)?;
        let v = self.out.add_vertex(p);
        self.vertices.insert(id, v);
        Ok(v)
    }

    /// A vertex for a bare `CARTESIAN_POINT` (poly loops).
    fn point_vertex(&mut self, id: u64) -> Res<VertexId> {
        if let Some(v) = self.points.get(&id) {
            return Ok(*v);
        }
        let p = self.point(id)?;
        let v = self.out.add_vertex(p);
        self.points.insert(id, v);
        Ok(v)
    }

    fn edge(&mut self, id: u64) -> Res<EdgeId> {
        if let Some(e) = self.edges.get(&id) {
            return Ok(*e);
        }
        let r = self.rec(id, "EDGE_CURVE")?;
        let start = self.vertex(self.reference(r, 1, "start vertex")?)?;
        let end = self.vertex(self.reference(r, 2, "end vertex")?)?;
        let curve = self.curve(self.reference(r, 3, "edge geometry")?)?;
        let same_sense = r.params.get(4).and_then(Param::as_bool).unwrap_or(true);
        let e = self.out.add_edge(Edge {
            start,
            end,
            curve,
            same_sense,
        });
        self.edges.insert(id, e);
        Ok(e)
    }

    /// `(edge, forward)` for an `ORIENTED_EDGE`.
    fn oriented_edge(&mut self, id: u64, depth: usize) -> Res<OrientedEdge> {
        let inst = self.inst(id)?;
        if inst.is("EDGE_CURVE") {
            return Ok(OrientedEdge {
                edge: self.edge(id)?,
                forward: true,
            });
        }
        if depth > 4 {
            return Err(invalid(format!("#{id}: oriented edge nesting too deep")));
        }
        let r = self.rec(id, "ORIENTED_EDGE")?;
        let inner = self.reference(r, 3, "edge element")?;
        let orientation = r.params.get(4).and_then(Param::as_bool).unwrap_or(true);
        let oe = self.oriented_edge(inner, depth + 1)?;
        Ok(OrientedEdge {
            edge: oe.edge,
            forward: oe.forward == orientation,
        })
    }

    fn loop_(&mut self, id: u64) -> Res<Loop> {
        let inst = self.inst(id)?;
        if let Some(r) = inst.record("EDGE_LOOP") {
            let list = r
                .params
                .get(1)
                .and_then(Param::as_list)
                .ok_or_else(|| invalid(format!("#{id}: edge loop without edges")))?;
            let ids: Vec<u64> = list.iter().filter_map(Param::as_ref_id).collect();
            let mut edges = Vec::with_capacity(ids.len());
            for oe in ids {
                edges.push(self.oriented_edge(oe, 0)?);
            }
            if edges.is_empty() {
                return Err(invalid(format!("#{id}: empty edge loop")));
            }
            return Ok(Loop::Edges(edges));
        }
        if let Some(r) = inst.record("VERTEX_LOOP") {
            return Ok(Loop::Vertex(self.vertex(self.reference(r, 1, "vertex")?)?));
        }
        if let Some(r) = inst.record("POLY_LOOP") {
            let ids: Vec<u64> = r
                .params
                .get(1)
                .and_then(Param::as_list)
                .ok_or_else(|| invalid(format!("#{id}: poly loop without points")))?
                .iter()
                .filter_map(Param::as_ref_id)
                .collect();
            let mut vs = Vec::with_capacity(ids.len());
            for p in ids {
                vs.push(self.point_vertex(p)?);
            }
            vs.dedup();
            if vs.len() > 1 && vs.first() == vs.last() {
                vs.pop();
            }
            if vs.len() < 3 {
                return Err(invalid(format!(
                    "#{id}: poly loop with fewer than 3 points"
                )));
            }
            let mut edges = Vec::with_capacity(vs.len());
            for k in 0..vs.len() {
                let (a, b) = (vs[k], vs[(k + 1) % vs.len()]);
                edges.push(self.poly_edge(a, b));
            }
            return Ok(Loop::Edges(edges));
        }
        Err(invalid(format!(
            "#{id} ({}) is not a loop",
            self.type_label(id)
        )))
    }

    /// The straight edge between two poly-loop vertices, shared by both faces using it.
    fn poly_edge(&mut self, a: VertexId, b: VertexId) -> OrientedEdge {
        let key = if a.0 <= b.0 { (a, b) } else { (b, a) };
        if let Some(&e) = self.poly_edges.get(&key) {
            return OrientedEdge {
                edge: e,
                forward: self.out.edges[e.index()].start == a,
            };
        }
        let (pa, pb) = (self.out.vertices[a.index()], self.out.vertices[b.index()]);
        let direction = (pb - pa).try_normalize(0.0).unwrap_or_else(Vector3::x);
        let curve = self.out.add_curve(Curve::Line {
            origin: pa,
            direction,
        });
        let edge = self.out.add_edge(Edge {
            start: a,
            end: b,
            curve,
            same_sense: true,
        });
        self.poly_edges.insert(key, edge);
        OrientedEdge {
            edge,
            forward: true,
        }
    }

    fn face(&mut self, id: u64) -> Res<FaceId> {
        if let Some(f) = self.faces.get(&id) {
            return Ok(*f);
        }
        let inst = self.inst(id)?;
        let r = inst
            .record("ADVANCED_FACE")
            .or_else(|| inst.record("FACE_SURFACE"))
            .or_else(|| inst.record("FACE"))
            .ok_or_else(|| invalid(format!("#{id} ({}) is not a face", self.type_label(id))))?;
        let name = r
            .params
            .first()
            .and_then(Param::as_str)
            .unwrap_or_default()
            .to_string();
        let bound_ids: Vec<u64> = r
            .params
            .get(1)
            .and_then(Param::as_list)
            .map(|l| l.iter().filter_map(Param::as_ref_id).collect())
            .unwrap_or_default();
        let surface_ref = r.params.get(2).and_then(Param::as_ref_id);
        let same_sense = r.params.get(3).and_then(Param::as_bool).unwrap_or(true);
        let mut bounds = Vec::with_capacity(bound_ids.len());
        for b in bound_ids {
            let binst = self.inst(b)?;
            let outer = binst.is("FACE_OUTER_BOUND");
            let br = binst
                .record("FACE_BOUND")
                .or_else(|| binst.record("FACE_OUTER_BOUND"))
                .ok_or_else(|| invalid(format!("#{b} is not a face bound")))?;
            let lp = self.reference(br, 1, "bound loop")?;
            let orientation = br.params.get(2).and_then(Param::as_bool).unwrap_or(true);
            bounds.push(FaceBound {
                r#loop: self.loop_(lp)?,
                orientation,
                outer,
            });
        }
        let surface = match surface_ref {
            Some(s) => self.surface(s)?,
            None => {
                // Faces without geometry (faceted breps): the plane of the outer polygon.
                let frame = self.polygon_frame(&bounds).ok_or_else(|| {
                    invalid(format!("#{id}: face without surface and without a plane"))
                })?;
                self.out.add_surface(Surface::Plane { frame })
            }
        };
        let f = self.out.add_face(Face {
            surface,
            same_sense,
            bounds,
            name,
            color: None,
        });
        self.faces.insert(id, f);
        self.styled_faces.entry(id).or_default().push(f);
        Ok(f)
    }

    /// The plane of a face's first edge loop by Newell's method, oriented with the loop.
    fn polygon_frame(&self, bounds: &[FaceBound]) -> Option<Frame> {
        let b = bounds.iter().find(|b| b.outer).or(bounds.first())?;
        let Loop::Edges(edges) = &b.r#loop else {
            return None;
        };
        let pts: Vec<Point3> = edges
            .iter()
            .map(|oe| {
                let e = &self.out.edges[oe.edge.index()];
                self.out.vertices[if oe.forward { e.start } else { e.end }.index()]
            })
            .collect();
        let mut n = Vector3::zeros();
        for (i, a) in pts.iter().enumerate() {
            let c = pts[(i + 1) % pts.len()];
            n += a.coords.cross(&c.coords);
        }
        if !b.orientation {
            n = -n;
        }
        Frame::new(*pts.first()?, n, Some(pts.get(1)? - pts[0]))
    }

    /// A shell, with every face's orientation flag flipped when `reversed`.
    fn shell(&mut self, id: u64, reversed: bool) -> Res<ShellId> {
        if let Some(s) = self.shells.get(&(id, !reversed)) {
            return Ok(*s);
        }
        let inst = self.inst(id)?;
        if let Some(r) = inst
            .record("ORIENTED_CLOSED_SHELL")
            .or_else(|| inst.record("ORIENTED_OPEN_SHELL"))
        {
            let inner = self.reference(r, 2, "shell element")?;
            let orientation = r.params.get(3).and_then(Param::as_bool).unwrap_or(true);
            let s = self.shell(inner, reversed == orientation)?;
            self.shells.insert((id, !reversed), s);
            return Ok(s);
        }
        let closed = inst.is("CLOSED_SHELL");
        let r = inst
            .record("CLOSED_SHELL")
            .or_else(|| inst.record("OPEN_SHELL"))
            .or_else(|| inst.record("CONNECTED_FACE_SET"))
            .ok_or_else(|| invalid(format!("#{id} ({}) is not a shell", self.type_label(id))))?;
        let face_ids: Vec<u64> = r
            .params
            .get(1)
            .and_then(Param::as_list)
            .map(|l| l.iter().filter_map(Param::as_ref_id).collect())
            .unwrap_or_default();
        let mut faces = Vec::with_capacity(face_ids.len());
        for f in face_ids {
            let finst = self.inst(f)?;
            let (face, orient) = if let Some(of) = finst.record("ORIENTED_FACE") {
                let inner = self.reference(of, 2, "face element")?;
                let o = of.params.get(3).and_then(Param::as_bool).unwrap_or(true);
                (self.face(inner)?, o)
            } else {
                (self.face(f)?, true)
            };
            faces.push((face, orient != reversed));
        }
        let s = self.out.add_shell(Shell { faces, closed });
        self.shells.insert((id, !reversed), s);
        self.styled_shells.entry(id).or_default().push(s);
        Ok(s)
    }

    /// A solid-like representation item; `None` for items that are not solids
    /// (placements, curves, …).
    fn solid_item(&mut self, id: u64) -> Res<Option<SolidId>> {
        if let Some(s) = self.solids.get(&id) {
            return Ok(Some(*s));
        }
        let inst = self.inst(id)?;
        let Some(name) = inst.simple_name() else {
            return Ok(None);
        };
        let r = self.simple(id)?;
        let label = r
            .params
            .first()
            .and_then(Param::as_str)
            .unwrap_or_default()
            .to_string();
        let kind = match name {
            "MANIFOLD_SOLID_BREP" | "FACETED_BREP" => SolidKind::Manifold {
                outer: self.shell(self.reference(r, 1, "outer shell")?, false)?,
                voids: Vec::new(),
            },
            "BREP_WITH_VOIDS" => {
                let outer = self.shell(self.reference(r, 1, "outer shell")?, false)?;
                let ids: Vec<u64> = r
                    .params
                    .get(2)
                    .and_then(Param::as_list)
                    .map(|l| l.iter().filter_map(Param::as_ref_id).collect())
                    .unwrap_or_default();
                let mut voids = Vec::new();
                for v in ids {
                    voids.push(self.shell(v, false)?);
                }
                SolidKind::Manifold { outer, voids }
            }
            "SHELL_BASED_SURFACE_MODEL" => {
                let ids: Vec<u64> = r
                    .params
                    .get(1)
                    .and_then(Param::as_list)
                    .map(|l| l.iter().filter_map(Param::as_ref_id).collect())
                    .unwrap_or_default();
                let mut shells = Vec::new();
                for s in ids {
                    shells.push(self.shell(s, false)?);
                }
                SolidKind::Surfaces { shells }
            }
            "BOUNDING_BOX" | "CSG_SOLID" | "EXTRUDED_AREA_SOLID" | "REVOLVED_AREA_SOLID" => {
                self.warn(format!("{name} solids are not supported; skipped"));
                return Ok(None);
            }
            _ => return Ok(None),
        };
        let s = self.out.add_solid(Solid {
            name: label,
            kind,
            color: None,
        });
        self.solids.insert(id, s);
        Ok(Some(s))
    }
}

fn is_solid_item(inst: Option<&Instance>) -> bool {
    inst.and_then(Instance::simple_name).is_some_and(|n| {
        matches!(
            n,
            "MANIFOLD_SOLID_BREP"
                | "FACETED_BREP"
                | "BREP_WITH_VOIDS"
                | "SHELL_BASED_SURFACE_MODEL"
        )
    })
}

fn si_prefix(p: &str) -> Option<f64> {
    Some(match p {
        "EXA" => 1e18,
        "PETA" => 1e15,
        "TERA" => 1e12,
        "GIGA" => 1e9,
        "MEGA" => 1e6,
        "KILO" => 1e3,
        "HECTO" => 1e2,
        "DECA" => 1e1,
        "DECI" => 1e-1,
        "CENTI" => 1e-2,
        "MILLI" => 1e-3,
        "MICRO" => 1e-6,
        "NANO" => 1e-9,
        "PICO" => 1e-12,
        "FEMTO" => 1e-15,
        "ATTO" => 1e-18,
        _ => return None,
    })
}

fn predefined_color(name: &str) -> Option<Rgb> {
    Some(match name.to_ascii_lowercase().as_str() {
        "red" => [1.0, 0.0, 0.0],
        "green" => [0.0, 1.0, 0.0],
        "blue" => [0.0, 0.0, 1.0],
        "yellow" => [1.0, 1.0, 0.0],
        "magenta" => [1.0, 0.0, 1.0],
        "cyan" => [0.0, 1.0, 1.0],
        "black" => [0.0, 0.0, 0.0],
        "white" => [1.0, 1.0, 1.0],
        _ => return None,
    })
}

fn collect_refs(params: &[Param], out: &mut Vec<u64>) {
    for p in params {
        match p {
            Param::Ref(r) => out.push(*r),
            Param::List(l) => collect_refs(l, out),
            Param::Typed(_, v) => collect_refs(std::slice::from_ref(v), out),
            _ => {}
        }
    }
}

fn real_list(p: Option<&Param>) -> Option<Vec<f64>> {
    p?.as_list()?
        .iter()
        .map(|v| v.as_real().filter(|x| x.is_finite()))
        .collect()
}

fn int_list(p: Option<&Param>) -> Option<Vec<u32>> {
    p?.as_list()?
        .iter()
        .map(|v| v.as_int().and_then(|i| u32::try_from(i).ok()))
        .collect()
}

/// Knots for B-splines that do not list them: Bézier (one span), quasi-uniform (clamped,
/// uniform interior) and uniform (unclamped) forms.
fn implicit_knots(inst: &Instance, degree: u32, n: usize) -> (Vec<f64>, Vec<u32>) {
    let d = degree as usize;
    if inst.is("UNIFORM_CURVE") || inst.is("UNIFORM_SURFACE") {
        let count = n + d + 1;
        return (
            (0..count).map(|i| i as f64 - d as f64).collect(),
            vec![1; count],
        );
    }
    if inst.is("BEZIER_CURVE") || inst.is("BEZIER_SURFACE") {
        // Piecewise Bézier: spans of `degree` control points share end points.
        let spans = ((n - 1) / d.max(1)).max(1);
        let mut mults = vec![degree; spans + 1];
        mults[0] = degree + 1;
        mults[spans] = degree + 1;
        return ((0..=spans).map(|i| i as f64).collect(), mults);
    }
    // Quasi-uniform (and the fallback): clamped with uniform interior knots.
    let spans = n - d;
    let mut mults = vec![1u32; spans + 1];
    mults[0] = degree + 1;
    mults[spans] = degree + 1;
    ((0..=spans).map(|i| i as f64).collect(), mults)
}

fn check_knots(id: u64, knots: &[f64], mults: &[u32], n: usize, degree: u32) -> Res<()> {
    if knots.len() != mults.len() || knots.is_empty() {
        return Err(invalid(format!(
            "#{id}: knot and multiplicity counts differ"
        )));
    }
    if knots.windows(2).any(|w| w[1] < w[0]) {
        return Err(invalid(format!("#{id}: knots are not increasing")));
    }
    let total: usize = mults.iter().map(|m| *m as usize).sum();
    if total != n + degree as usize + 1 {
        return Err(invalid(format!(
            "#{id}: {total} knots for {n} control points of degree {degree}"
        )));
    }
    Ok(())
}
