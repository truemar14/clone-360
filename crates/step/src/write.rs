//! [`BrepExchange`] → STEP AP214 or AP242.
//!
//! Writes the subset every CAD system reads: one geometric context with units, advanced
//! B-rep solids (`MANIFOLD_SOLID_BREP`, `BREP_WITH_VOIDS`) or shell-based surface models,
//! products with their part numbers and names, assemblies as
//! `NEXT_ASSEMBLY_USAGE_OCCURRENCE` with item-defined transformations (the layout OCCT,
//! Fusion and Onshape write), and body and face colours as styled items.
//!
//! Faces are written without p-curves; readers compute them from the 3D edges.

use std::collections::HashMap;
use std::io::Write;

use c360_core_math::{Point3, Vector3};

use crate::StepError;
use crate::brep::*;
use crate::p21::{Args, Writer};

/// Which application protocol to declare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Schema {
    /// AP214 (`AUTOMOTIVE_DESIGN`), the most widely read.
    Ap214,
    /// AP242 (`AP242_MANAGED_MODEL_BASED_3D_ENGINEERING`), the current standard.
    #[default]
    Ap242,
}

/// The length unit coordinates are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StepUnit {
    /// Micrometre.
    Micrometre,
    /// Millimetre.
    #[default]
    Millimetre,
    /// Centimetre.
    Centimetre,
    /// Metre.
    Metre,
    /// Inch (25.4 mm).
    Inch,
    /// Foot (304.8 mm).
    Foot,
}

impl StepUnit {
    /// Millimetres per unit.
    pub fn mm(self) -> f64 {
        match self {
            Self::Micrometre => 1e-3,
            Self::Millimetre => 1.0,
            Self::Centimetre => 10.0,
            Self::Metre => 1000.0,
            Self::Inch => 25.4,
            Self::Foot => 304.8,
        }
    }
}

/// Options for [`write_step`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WriteOptions {
    /// Application protocol.
    pub schema: Schema,
    /// Length unit.
    pub unit: StepUnit,
    /// Name recorded in the header (`FILE_NAME`).
    pub name: String,
    /// Author recorded in the header.
    pub author: String,
    /// Organization recorded in the header.
    pub organization: String,
    /// Time stamp for the header (ISO 8601); the current UTC time when `None`.
    pub timestamp: Option<String>,
}

/// Write `brep` as a STEP file.
pub fn write_step(
    brep: &BrepExchange,
    out: &mut dyn Write,
    options: &WriteOptions,
) -> Result<(), StepError> {
    brep.validate().map_err(StepError::Invalid)?;
    if brep.solids.is_empty() {
        return Err(StepError::Invalid("nothing to write: no bodies".into()));
    }
    for c in &brep.curves {
        if let Curve::Unsupported { type_name } = c {
            return Err(StepError::Unsupported(format!(
                "writing {type_name} curves"
            )));
        }
    }
    for s in &brep.surfaces {
        if let Surface::Unsupported { type_name } = s {
            return Err(StepError::Unsupported(format!(
                "writing {type_name} surfaces"
            )));
        }
    }
    let mut w = StepWriter::new(brep, out, options)?;
    w.body()?;
    w.w.finish()?;
    Ok(())
}

struct StepWriter<'a, W: Write> {
    b: &'a BrepExchange,
    w: Writer<W>,
    /// Millimetres per file unit; lengths are divided by it (division keeps whole
    /// units exact, e.g. 25.4 mm is exactly 1 inch).
    k: f64,
    context: u64,
    app_context: u64,
    curves: HashMap<CurveId, u64>,
    surfaces: HashMap<SurfaceId, u64>,
    vertices: HashMap<VertexId, u64>,
    edges: HashMap<EdgeId, u64>,
    faces: HashMap<(FaceId, bool), u64>,
    solids: HashMap<SolidId, u64>,
    colors: HashMap<[u64; 3], u64>,
}

fn now_iso8601() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

impl<'a, W: Write> StepWriter<'a, W> {
    fn new(b: &'a BrepExchange, out: W, o: &WriteOptions) -> Result<Self, StepError> {
        let schema = match o.schema {
            Schema::Ap214 => "'AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'",
            Schema::Ap242 => {
                "'AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'"
            }
        };
        let stamp = o.timestamp.clone().unwrap_or_else(now_iso8601);
        let system = format!("Clone 360 {}", env!("CARGO_PKG_VERSION"));
        let header = [
            (
                "FILE_DESCRIPTION",
                Args::new().raw("('Clone 360 model')").s("2;1"),
            ),
            (
                "FILE_NAME",
                Args::new()
                    .s(&o.name)
                    .s(&stamp)
                    .raw(&format!("({})", crate::p21::encode_string(&o.author)))
                    .raw(&format!("({})", crate::p21::encode_string(&o.organization)))
                    .s(&system)
                    .s(&system)
                    .s(""),
            ),
            ("FILE_SCHEMA", Args::new().raw(&format!("({schema})"))),
        ];
        let mut w = Writer::new(out, &header)?;
        let (ap_name, ap_year, ctx_name) = match o.schema {
            Schema::Ap214 => (
                "automotive_design",
                2000,
                "core data for automotive mechanical design processes",
            ),
            Schema::Ap242 => (
                "ap242_managed_model_based_3d_engineering",
                2013,
                "Managed model based 3d engineering",
            ),
        };
        let app_context = w.add("APPLICATION_CONTEXT", Args::new().s(ctx_name))?;
        w.add(
            "APPLICATION_PROTOCOL_DEFINITION",
            Args::new()
                .s("international standard")
                .s(ap_name)
                .i(ap_year)
                .r(app_context),
        )?;
        let length = match o.unit {
            StepUnit::Micrometre
            | StepUnit::Millimetre
            | StepUnit::Centimetre
            | StepUnit::Metre => {
                let prefix = match o.unit {
                    StepUnit::Micrometre => Some("MICRO"),
                    StepUnit::Millimetre => Some("MILLI"),
                    StepUnit::Centimetre => Some("CENTI"),
                    _ => None,
                };
                let si = match prefix {
                    Some(p) => Args::new().e(p).e("METRE"),
                    None => Args::new().raw("$").e("METRE"),
                };
                w.add_complex(&[
                    ("LENGTH_UNIT", Args::new()),
                    ("NAMED_UNIT", Args::new().raw("*")),
                    ("SI_UNIT", si),
                ])?
            }
            StepUnit::Inch | StepUnit::Foot => {
                let mm = w.add_complex(&[
                    ("LENGTH_UNIT", Args::new()),
                    ("NAMED_UNIT", Args::new().raw("*")),
                    ("SI_UNIT", Args::new().e("MILLI").e("METRE")),
                ])?;
                let measure = w.add(
                    "LENGTH_MEASURE_WITH_UNIT",
                    Args::new()
                        .raw(&format!(
                            "LENGTH_MEASURE({})",
                            crate::p21::format_real(o.unit.mm())
                        ))
                        .r(mm),
                )?;
                let dims = w.add(
                    "DIMENSIONAL_EXPONENTS",
                    Args::new().f(1.0).f(0.0).f(0.0).f(0.0).f(0.0).f(0.0).f(0.0),
                )?;
                let name = if o.unit == StepUnit::Inch {
                    "INCH"
                } else {
                    "FOOT"
                };
                w.add_complex(&[
                    ("CONVERSION_BASED_UNIT", Args::new().s(name).r(measure)),
                    ("LENGTH_UNIT", Args::new()),
                    ("NAMED_UNIT", Args::new().r(dims)),
                ])?
            }
        };
        let angle = w.add_complex(&[
            ("NAMED_UNIT", Args::new().raw("*")),
            ("PLANE_ANGLE_UNIT", Args::new()),
            ("SI_UNIT", Args::new().raw("$").e("RADIAN")),
        ])?;
        let solid_angle = w.add_complex(&[
            ("NAMED_UNIT", Args::new().raw("*")),
            ("SI_UNIT", Args::new().raw("$").e("STERADIAN")),
            ("SOLID_ANGLE_UNIT", Args::new()),
        ])?;
        let k = o.unit.mm();
        let uncertainty = w.add(
            "UNCERTAINTY_MEASURE_WITH_UNIT",
            Args::new()
                .raw(&format!(
                    "LENGTH_MEASURE({})",
                    crate::p21::format_real(1e-6 / k)
                ))
                .r(length)
                .s("distance_accuracy_value")
                .s("confusion accuracy"),
        )?;
        let context = w.add_complex(&[
            ("GEOMETRIC_REPRESENTATION_CONTEXT", Args::new().i(3)),
            (
                "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT",
                Args::new().refs(&[uncertainty]),
            ),
            (
                "GLOBAL_UNIT_ASSIGNED_CONTEXT",
                Args::new().refs(&[length, angle, solid_angle]),
            ),
            (
                "REPRESENTATION_CONTEXT",
                Args::new()
                    .s("Context #1")
                    .s("3D Context with UNIT and UNCERTAINTY"),
            ),
        ])?;
        Ok(Self {
            b,
            w,
            k,
            context,
            app_context,
            curves: HashMap::new(),
            surfaces: HashMap::new(),
            vertices: HashMap::new(),
            edges: HashMap::new(),
            faces: HashMap::new(),
            solids: HashMap::new(),
            colors: HashMap::new(),
        })
    }

    fn body(&mut self) -> Result<(), StepError> {
        let b = self.b;
        // Products: a file with bodies but no products gets one product for all of them.
        let products: Vec<Product> = if b.products.is_empty() {
            vec![Product {
                id: "Part".into(),
                name: "Part".into(),
                description: String::new(),
                solids: (0..b.solids.len() as u32).map(SolidId).collect(),
            }]
        } else {
            b.products.clone()
        };
        // An identity placement shared by every representation: the origin of every
        // assembly placement's item-defined transformation.
        let identity = self.axis(&Frame::world())?;
        let mut pds: Vec<u64> = Vec::with_capacity(products.len());
        let mut reps: Vec<u64> = Vec::with_capacity(products.len());
        let mut child_axes: Vec<u64> = vec![0; b.occurrences.len()];
        for (pi, p) in products.iter().enumerate() {
            let mut items = vec![identity];
            for (oi, o) in b.occurrences.iter().enumerate() {
                if o.parent.index() == pi {
                    let ax = self.axis(&Frame::from_rigid(&o.placement))?;
                    child_axes[oi] = ax;
                    items.push(ax);
                }
            }
            let mut solid_items = Vec::new();
            let mut surface_model = false;
            for s in &p.solids {
                solid_items.push(self.solid(*s)?);
                surface_model |= matches!(b.solids[s.index()].kind, SolidKind::Surfaces { .. });
            }
            let rep_name = if surface_model {
                "MANIFOLD_SURFACE_SHAPE_REPRESENTATION"
            } else {
                "ADVANCED_BREP_SHAPE_REPRESENTATION"
            };
            let rep = if items.len() == 1 {
                items.extend(solid_items);
                self.w
                    .add(rep_name, Args::new().s("").refs(&items).r(self.context))?
            } else {
                // An assembly: placements in a plain shape representation, bodies of its
                // own (if any) in a related B-rep representation.
                let rep = self.w.add(
                    "SHAPE_REPRESENTATION",
                    Args::new().s("").refs(&items).r(self.context),
                )?;
                if !solid_items.is_empty() {
                    let mut own = vec![identity];
                    own.extend(solid_items);
                    let brep_rep = self
                        .w
                        .add(rep_name, Args::new().s("").refs(&own).r(self.context))?;
                    self.w.add(
                        "SHAPE_REPRESENTATION_RELATIONSHIP",
                        Args::new().s("").s("").r(rep).r(brep_rep),
                    )?;
                }
                rep
            };
            let pd = self.product(p, rep)?;
            pds.push(pd);
            reps.push(rep);
        }
        for (oi, o) in b.occurrences.iter().enumerate() {
            let (parent, child) = (o.parent.index(), o.child.index());
            let nauo = self.w.add(
                "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
                Args::new()
                    .s(&(oi + 1).to_string())
                    .s(&o.name)
                    .s("")
                    .r(pds[parent])
                    .r(pds[child])
                    .raw("$"),
            )?;
            let pds_occ = self.w.add(
                "PRODUCT_DEFINITION_SHAPE",
                Args::new().s("Placement").s("Placement of an item").r(nauo),
            )?;
            let idt = self.w.add(
                "ITEM_DEFINED_TRANSFORMATION",
                Args::new().s("").s("").r(identity).r(child_axes[oi]),
            )?;
            let rel = self.w.add_complex(&[
                (
                    "REPRESENTATION_RELATIONSHIP",
                    Args::new().s("").s("").r(reps[child]).r(reps[parent]),
                ),
                (
                    "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION",
                    Args::new().r(idt),
                ),
                ("SHAPE_REPRESENTATION_RELATIONSHIP", Args::new()),
            ])?;
            self.w.add(
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION",
                Args::new().r(rel).r(pds_occ),
            )?;
        }
        self.styles()
    }

    /// The product entities for `p`, whose shape is `rep`. Returns the product definition.
    fn product(&mut self, p: &Product, rep: u64) -> Result<u64, StepError> {
        let pc = self.w.add(
            "PRODUCT_CONTEXT",
            Args::new().s("").r(self.app_context).s("mechanical"),
        )?;
        let id = if p.id.is_empty() { &p.name } else { &p.id };
        let product = self.w.add(
            "PRODUCT",
            Args::new().s(id).s(&p.name).s(&p.description).refs(&[pc]),
        )?;
        self.w.add(
            "PRODUCT_RELATED_PRODUCT_CATEGORY",
            Args::new().s("part").raw("$").refs(&[product]),
        )?;
        let pdf = self.w.add(
            "PRODUCT_DEFINITION_FORMATION",
            Args::new().s("").s("").r(product),
        )?;
        let pdc = self.w.add(
            "PRODUCT_DEFINITION_CONTEXT",
            Args::new()
                .s("part definition")
                .r(self.app_context)
                .s("design"),
        )?;
        let pd = self.w.add(
            "PRODUCT_DEFINITION",
            Args::new().s("design").s("").r(pdf).r(pdc),
        )?;
        let pds = self
            .w
            .add("PRODUCT_DEFINITION_SHAPE", Args::new().s("").s("").r(pd))?;
        self.w
            .add("SHAPE_DEFINITION_REPRESENTATION", Args::new().r(pds).r(rep))?;
        Ok(pd)
    }

    /// Colours of bodies and faces as styled items in one presentation representation.
    fn styles(&mut self) -> Result<(), StepError> {
        let b = self.b;
        let mut styled = Vec::new();
        for (i, s) in b.solids.iter().enumerate() {
            if let (Some(c), Some(&item)) = (s.color, self.solids.get(&SolidId(i as u32))) {
                styled.push((item, c));
            }
        }
        let mut faces: Vec<((FaceId, bool), u64)> =
            self.faces.iter().map(|(k, v)| (*k, *v)).collect();
        faces.sort_unstable_by_key(|(_, id)| *id);
        for ((f, _), item) in faces {
            if let Some(c) = b.faces[f.index()].color {
                styled.push((item, c));
            }
        }
        if styled.is_empty() {
            return Ok(());
        }
        let mut items = Vec::with_capacity(styled.len());
        for (item, c) in styled {
            let psa = self.color_style(c)?;
            items.push(
                self.w
                    .add("STYLED_ITEM", Args::new().s("color").refs(&[psa]).r(item))?,
            );
        }
        self.w.add(
            "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
            Args::new().s("").refs(&items).r(self.context),
        )?;
        Ok(())
    }

    /// A presentation style assignment for a surface colour, shared per colour.
    fn color_style(&mut self, c: Rgb) -> Result<u64, StepError> {
        let key = c.map(f64::to_bits);
        if let Some(id) = self.colors.get(&key) {
            return Ok(*id);
        }
        let rgb = self
            .w
            .add("COLOUR_RGB", Args::new().s("").f(c[0]).f(c[1]).f(c[2]))?;
        let fasc = self
            .w
            .add("FILL_AREA_STYLE_COLOUR", Args::new().s("").r(rgb))?;
        let fas = self
            .w
            .add("FILL_AREA_STYLE", Args::new().s("").refs(&[fasc]))?;
        let ssfa = self.w.add("SURFACE_STYLE_FILL_AREA", Args::new().r(fas))?;
        let sss = self
            .w
            .add("SURFACE_SIDE_STYLE", Args::new().s("").refs(&[ssfa]))?;
        let ssu = self
            .w
            .add("SURFACE_STYLE_USAGE", Args::new().e("BOTH").r(sss))?;
        let psa = self
            .w
            .add("PRESENTATION_STYLE_ASSIGNMENT", Args::new().refs(&[ssu]))?;
        self.colors.insert(key, psa);
        Ok(psa)
    }

    // ----- geometry -----------------------------------------------------------------

    fn point(&mut self, p: &Point3) -> Result<u64, StepError> {
        let k = self.k;
        self.w.add(
            "CARTESIAN_POINT",
            Args::new().s("").reals(&[p.x / k, p.y / k, p.z / k]),
        )
    }

    fn direction(&mut self, d: &Vector3) -> Result<u64, StepError> {
        self.w
            .add("DIRECTION", Args::new().s("").reals(&[d.x, d.y, d.z]))
    }

    fn axis(&mut self, f: &Frame) -> Result<u64, StepError> {
        let o = self.point(&f.origin)?;
        let z = self.direction(&f.z)?;
        let x = self.direction(&f.x)?;
        self.w
            .add("AXIS2_PLACEMENT_3D", Args::new().s("").r(o).r(z).r(x))
    }

    fn vector(&mut self, d: &Vector3) -> Result<u64, StepError> {
        let dir = self.direction(d)?;
        self.w.add("VECTOR", Args::new().s("").r(dir).f(1.0))
    }

    fn curve(&mut self, c: CurveId) -> Result<u64, StepError> {
        if let Some(id) = self.curves.get(&c) {
            return Ok(*id);
        }
        let k = self.k;
        let id = match &self.b.curves[c.index()] {
            Curve::Line { origin, direction } => {
                let p = self.point(origin)?;
                let v = self.vector(direction)?;
                self.w.add("LINE", Args::new().s("").r(p).r(v))?
            }
            Curve::Circle { frame, radius } => {
                let a = self.axis(frame)?;
                self.w.add("CIRCLE", Args::new().s("").r(a).f(radius / k))?
            }
            Curve::Ellipse {
                frame,
                semi_axis_1,
                semi_axis_2,
            } => {
                let a = self.axis(frame)?;
                self.w.add(
                    "ELLIPSE",
                    Args::new().s("").r(a).f(semi_axis_1 / k).f(semi_axis_2 / k),
                )?
            }
            Curve::BSpline(bs) => self.bspline_curve(bs)?,
            Curve::Unsupported { type_name } => {
                return Err(StepError::Unsupported(format!(
                    "writing {type_name} curves"
                )));
            }
        };
        self.curves.insert(c, id);
        Ok(id)
    }

    fn bspline_curve(&mut self, bs: &BSplineCurve) -> Result<u64, StepError> {
        let mut pts = Vec::with_capacity(bs.control_points.len());
        for p in &bs.control_points {
            pts.push(self.point(p)?);
        }
        let mults: Vec<i64> = bs.multiplicities.iter().map(|m| i64::from(*m)).collect();
        if bs.weights.is_empty() || bs.weights.iter().all(|w| *w == 1.0) {
            return self.w.add(
                "B_SPLINE_CURVE_WITH_KNOTS",
                Args::new()
                    .s("")
                    .i(i64::from(bs.degree))
                    .refs(&pts)
                    .e("UNSPECIFIED")
                    .b(bs.closed)
                    .b(false)
                    .ints(&mults)
                    .reals(&bs.knots)
                    .e("UNSPECIFIED"),
            );
        }
        self.w.add_complex(&[
            ("BOUNDED_CURVE", Args::new()),
            (
                "B_SPLINE_CURVE",
                Args::new()
                    .i(i64::from(bs.degree))
                    .refs(&pts)
                    .e("UNSPECIFIED")
                    .b(bs.closed)
                    .b(false),
            ),
            (
                "B_SPLINE_CURVE_WITH_KNOTS",
                Args::new().ints(&mults).reals(&bs.knots).e("UNSPECIFIED"),
            ),
            ("CURVE", Args::new()),
            ("GEOMETRIC_REPRESENTATION_ITEM", Args::new()),
            ("RATIONAL_B_SPLINE_CURVE", Args::new().reals(&bs.weights)),
            ("REPRESENTATION_ITEM", Args::new().s("")),
        ])
    }

    fn surface(&mut self, s: SurfaceId) -> Result<u64, StepError> {
        if let Some(id) = self.surfaces.get(&s) {
            return Ok(*id);
        }
        let k = self.k;
        let id = match &self.b.surfaces[s.index()] {
            Surface::Plane { frame } => {
                let a = self.axis(frame)?;
                self.w.add("PLANE", Args::new().s("").r(a))?
            }
            Surface::Cylinder { frame, radius } => {
                let a = self.axis(frame)?;
                self.w
                    .add("CYLINDRICAL_SURFACE", Args::new().s("").r(a).f(radius / k))?
            }
            Surface::Cone {
                frame,
                radius,
                semi_angle,
            } => {
                let a = self.axis(frame)?;
                self.w.add(
                    "CONICAL_SURFACE",
                    Args::new().s("").r(a).f(radius / k).f(*semi_angle),
                )?
            }
            Surface::Sphere { frame, radius } => {
                let a = self.axis(frame)?;
                self.w
                    .add("SPHERICAL_SURFACE", Args::new().s("").r(a).f(radius / k))?
            }
            Surface::Torus {
                frame,
                major_radius,
                minor_radius,
            } => {
                let a = self.axis(frame)?;
                self.w.add(
                    "TOROIDAL_SURFACE",
                    Args::new()
                        .s("")
                        .r(a)
                        .f(major_radius / k)
                        .f(minor_radius / k),
                )?
            }
            Surface::BSpline(bs) => self.bspline_surface(bs)?,
            Surface::LinearExtrusion { curve, direction } => {
                let c = self.curve(*curve)?;
                let v = self.vector(direction)?;
                self.w
                    .add("SURFACE_OF_LINEAR_EXTRUSION", Args::new().s("").r(c).r(v))?
            }
            Surface::Revolution {
                curve,
                axis_origin,
                axis_direction,
            } => {
                let c = self.curve(*curve)?;
                let o = self.point(axis_origin)?;
                let d = self.direction(axis_direction)?;
                let ax = self.w.add("AXIS1_PLACEMENT", Args::new().s("").r(o).r(d))?;
                self.w
                    .add("SURFACE_OF_REVOLUTION", Args::new().s("").r(c).r(ax))?
            }
            Surface::Unsupported { type_name } => {
                return Err(StepError::Unsupported(format!(
                    "writing {type_name} surfaces"
                )));
            }
        };
        self.surfaces.insert(s, id);
        Ok(id)
    }

    fn bspline_surface(&mut self, bs: &BSplineSurface) -> Result<u64, StepError> {
        let mut rows = Vec::with_capacity(bs.control_points.len());
        for row in &bs.control_points {
            let mut ids = Vec::with_capacity(row.len());
            for p in row {
                ids.push(format!("#{}", self.point(p)?));
            }
            rows.push(format!("({})", ids.join(",")));
        }
        let net = format!("({})", rows.join(","));
        let um: Vec<i64> = bs.u_multiplicities.iter().map(|m| i64::from(*m)).collect();
        let vm: Vec<i64> = bs.v_multiplicities.iter().map(|m| i64::from(*m)).collect();
        let rational = !bs.weights.is_empty() && bs.weights.iter().flatten().any(|w| *w != 1.0);
        if !rational {
            return self.w.add(
                "B_SPLINE_SURFACE_WITH_KNOTS",
                Args::new()
                    .s("")
                    .i(i64::from(bs.u_degree))
                    .i(i64::from(bs.v_degree))
                    .raw(&net)
                    .e("UNSPECIFIED")
                    .b(bs.u_closed)
                    .b(bs.v_closed)
                    .b(false)
                    .ints(&um)
                    .ints(&vm)
                    .reals(&bs.u_knots)
                    .reals(&bs.v_knots)
                    .e("UNSPECIFIED"),
            );
        }
        let weights = bs
            .weights
            .iter()
            .map(|row| {
                format!(
                    "({})",
                    row.iter()
                        .map(|w| crate::p21::format_real(*w))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        self.w.add_complex(&[
            ("BOUNDED_SURFACE", Args::new()),
            (
                "B_SPLINE_SURFACE",
                Args::new()
                    .i(i64::from(bs.u_degree))
                    .i(i64::from(bs.v_degree))
                    .raw(&net)
                    .e("UNSPECIFIED")
                    .b(bs.u_closed)
                    .b(bs.v_closed)
                    .b(false),
            ),
            (
                "B_SPLINE_SURFACE_WITH_KNOTS",
                Args::new()
                    .ints(&um)
                    .ints(&vm)
                    .reals(&bs.u_knots)
                    .reals(&bs.v_knots)
                    .e("UNSPECIFIED"),
            ),
            ("GEOMETRIC_REPRESENTATION_ITEM", Args::new()),
            (
                "RATIONAL_B_SPLINE_SURFACE",
                Args::new().raw(&format!("({weights})")),
            ),
            ("REPRESENTATION_ITEM", Args::new().s("")),
            ("SURFACE", Args::new()),
        ])
    }

    // ----- topology -----------------------------------------------------------------

    fn vertex(&mut self, v: VertexId) -> Result<u64, StepError> {
        if let Some(id) = self.vertices.get(&v) {
            return Ok(*id);
        }
        let p = self.point(&self.b.vertices[v.index()])?;
        let id = self.w.add("VERTEX_POINT", Args::new().s("").r(p))?;
        self.vertices.insert(v, id);
        Ok(id)
    }

    fn edge(&mut self, e: EdgeId) -> Result<u64, StepError> {
        if let Some(id) = self.edges.get(&e) {
            return Ok(*id);
        }
        let edge = &self.b.edges[e.index()];
        let v1 = self.vertex(edge.start)?;
        let v2 = self.vertex(edge.end)?;
        let c = self.curve(edge.curve)?;
        let id = self.w.add(
            "EDGE_CURVE",
            Args::new().s("").r(v1).r(v2).r(c).b(edge.same_sense),
        )?;
        self.edges.insert(e, id);
        Ok(id)
    }

    /// A face; `reversed` writes it with the opposite orientation (flipped sense and
    /// bounds), which is how shells that use a face reversed are written.
    fn face(&mut self, f: FaceId, reversed: bool) -> Result<u64, StepError> {
        if let Some(id) = self.faces.get(&(f, reversed)) {
            return Ok(*id);
        }
        let face = &self.b.faces[f.index()];
        let mut bounds = Vec::with_capacity(face.bounds.len());
        for (i, bound) in face.bounds.iter().enumerate() {
            let lp = match &bound.r#loop {
                Loop::Edges(edges) => {
                    let mut oes = Vec::with_capacity(edges.len());
                    for oe in edges {
                        let e = self.edge(oe.edge)?;
                        oes.push(self.w.add(
                            "ORIENTED_EDGE",
                            Args::new().s("").raw("*").raw("*").r(e).b(oe.forward),
                        )?);
                    }
                    self.w.add("EDGE_LOOP", Args::new().s("").refs(&oes))?
                }
                Loop::Vertex(v) => {
                    let v = self.vertex(*v)?;
                    self.w.add("VERTEX_LOOP", Args::new().s("").r(v))?
                }
            };
            let outer = bound.outer || (i == 0 && !face.bounds.iter().any(|b| b.outer));
            let name = if outer {
                "FACE_OUTER_BOUND"
            } else {
                "FACE_BOUND"
            };
            bounds.push(self.w.add(
                name,
                Args::new().s("").r(lp).b(bound.orientation != reversed),
            )?);
        }
        let s = self.surface(face.surface)?;
        let id = self.w.add(
            "ADVANCED_FACE",
            Args::new()
                .s(&face.name)
                .refs(&bounds)
                .r(s)
                .b(face.same_sense != reversed),
        )?;
        self.faces.insert((f, reversed), id);
        Ok(id)
    }

    /// A shell; `reversed` writes every face flipped (void shells).
    fn shell(&mut self, s: ShellId, reversed: bool) -> Result<u64, StepError> {
        let shell = &self.b.shells[s.index()];
        let mut faces = Vec::with_capacity(shell.faces.len());
        for (f, orient) in &shell.faces {
            faces.push(self.face(*f, *orient == reversed)?);
        }
        let name = if shell.closed {
            "CLOSED_SHELL"
        } else {
            "OPEN_SHELL"
        };
        self.w.add(name, Args::new().s("").refs(&faces))
    }

    fn solid(&mut self, s: SolidId) -> Result<u64, StepError> {
        if let Some(id) = self.solids.get(&s) {
            return Ok(*id);
        }
        let solid = &self.b.solids[s.index()];
        let id = match &solid.kind {
            SolidKind::Manifold { outer, voids } if voids.is_empty() => {
                let sh = self.shell(*outer, false)?;
                self.w
                    .add("MANIFOLD_SOLID_BREP", Args::new().s(&solid.name).r(sh))?
            }
            SolidKind::Manifold { outer, voids } => {
                let sh = self.shell(*outer, false)?;
                let mut vs = Vec::with_capacity(voids.len());
                for v in voids {
                    // The closed shell bounds the void from the material side; the
                    // oriented shell turns it to face away from the material.
                    let inner = self.shell(*v, true)?;
                    vs.push(self.w.add(
                        "ORIENTED_CLOSED_SHELL",
                        Args::new().s("").raw("*").r(inner).b(false),
                    )?);
                }
                self.w.add(
                    "BREP_WITH_VOIDS",
                    Args::new().s(&solid.name).r(sh).refs(&vs),
                )?
            }
            SolidKind::Surfaces { shells } => {
                let mut ids = Vec::with_capacity(shells.len());
                for sh in shells {
                    ids.push(self.shell(*sh, false)?);
                }
                self.w.add(
                    "SHELL_BASED_SURFACE_MODEL",
                    Args::new().s(&solid.name).refs(&ids),
                )?
            }
        };
        self.solids.insert(s, id);
        Ok(id)
    }
}
