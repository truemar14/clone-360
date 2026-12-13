//! `BrepExchange`: a neutral boundary-representation model for exact-geometry formats.
//!
//! This mirrors what STEP (and later IGES) can say about solids: analytic and NURBS
//! curves and surfaces, vertices, edges, loops, faces, shells and solids, grouped into
//! products and assembled by occurrences. It deliberately mirrors STEP rather than
//! `topology`; [`crate::topo`] converts between this and `c360_topology::Solid` so neither
//! side's internal representation leaks into the other.
//!
//! Entities live in flat arenas addressed by typed indices, the way STEP shares them by
//! instance id: an edge used by two faces appears once. All lengths are millimetres;
//! importers convert from the file's unit. Angles are radians.

use c360_core_math::{Point3, Rigid3, Vector3};

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u32);

        impl $name {
            /// The arena index.
            pub fn index(self) -> usize {
                self.0 as usize
            }
        }
    )*};
}

ids! {
    /// Index into [`BrepExchange::curves`].
    CurveId,
    /// Index into [`BrepExchange::surfaces`].
    SurfaceId,
    /// Index into [`BrepExchange::vertices`].
    VertexId,
    /// Index into [`BrepExchange::edges`].
    EdgeId,
    /// Index into [`BrepExchange::faces`].
    FaceId,
    /// Index into [`BrepExchange::shells`].
    ShellId,
    /// Index into [`BrepExchange::solids`].
    SolidId,
    /// Index into [`BrepExchange::products`].
    ProductId,
}

/// A right-handed placement: origin, main axis `z` and reference direction `x`
/// (STEP's `AXIS2_PLACEMENT_3D`). `z` and `x` are unit length and perpendicular.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Origin.
    pub origin: Point3,
    /// Main axis (unit).
    pub z: Vector3,
    /// Reference direction (unit, perpendicular to `z`).
    pub x: Vector3,
}

impl Frame {
    /// The world frame.
    pub fn world() -> Self {
        Self {
            origin: Point3::origin(),
            z: Vector3::z(),
            x: Vector3::x(),
        }
    }

    /// The third axis, `z × x`.
    pub fn y(&self) -> Vector3 {
        self.z.cross(&self.x)
    }

    /// Build a frame from an origin, an axis and an optional reference direction, making
    /// the result orthonormal the way STEP does (`x` is projected perpendicular to `z`; if
    /// absent or parallel, an arbitrary perpendicular is chosen). Returns `None` if `z` is
    /// zero.
    pub fn new(origin: Point3, z: Vector3, x: Option<Vector3>) -> Option<Self> {
        let z = z.try_normalize(1e-300)?;
        let x = x
            .map(|x| x - z * z.dot(&x))
            .and_then(|x| x.try_normalize(1e-12))
            .unwrap_or_else(|| {
                let helper = if z.x.abs() < 0.9 {
                    Vector3::x()
                } else {
                    Vector3::y()
                };
                (helper - z * z.dot(&helper)).normalize()
            });
        Some(Self { origin, z, x })
    }

    /// The rigid transform that maps the world frame onto this frame.
    pub fn to_rigid(&self) -> Rigid3 {
        use c360_core_math::nalgebra::{Matrix3, Rotation3, Translation3, UnitQuaternion};
        let m = Matrix3::from_columns(&[self.x, self.y(), self.z]);
        let rot = UnitQuaternion::from_rotation_matrix(&Rotation3::from_matrix_unchecked(m));
        Rigid3::from_parts(Translation3::from(self.origin.coords), rot)
    }

    /// The frame that the world frame is mapped onto by `t`.
    pub fn from_rigid(t: &Rigid3) -> Self {
        Self {
            origin: t.translation.vector.into(),
            z: t.rotation * Vector3::z(),
            x: t.rotation * Vector3::x(),
        }
    }
}

/// A non-uniform rational B-spline curve.
#[derive(Debug, Clone, PartialEq)]
pub struct BSplineCurve {
    /// Polynomial degree (order - 1).
    pub degree: u32,
    /// Control points.
    pub control_points: Vec<Point3>,
    /// Weights, one per control point, or empty for a non-rational curve.
    pub weights: Vec<f64>,
    /// Distinct knot values, increasing.
    pub knots: Vec<f64>,
    /// Multiplicity of each entry in `knots`. Their sum is
    /// `control_points.len() + degree + 1`.
    pub multiplicities: Vec<u32>,
    /// The curve is closed (start and end coincide).
    pub closed: bool,
}

/// A non-uniform rational B-spline surface.
#[derive(Debug, Clone, PartialEq)]
pub struct BSplineSurface {
    /// Degree in u.
    pub u_degree: u32,
    /// Degree in v.
    pub v_degree: u32,
    /// Control net, row-major: `control_points[i][j]` is the i-th in u, j-th in v.
    pub control_points: Vec<Vec<Point3>>,
    /// Weights with the same shape as `control_points`, or empty when non-rational.
    pub weights: Vec<Vec<f64>>,
    /// Distinct u knots.
    pub u_knots: Vec<f64>,
    /// Multiplicities of `u_knots`.
    pub u_multiplicities: Vec<u32>,
    /// Distinct v knots.
    pub v_knots: Vec<f64>,
    /// Multiplicities of `v_knots`.
    pub v_multiplicities: Vec<u32>,
    /// Closed in u.
    pub u_closed: bool,
    /// Closed in v.
    pub v_closed: bool,
}

/// The unbounded geometry an edge lies on.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve {
    /// Infinite line through `origin` along unit `direction`, parameterised by length.
    Line {
        /// A point on the line.
        origin: Point3,
        /// Unit direction.
        direction: Vector3,
    },
    /// Circle in the frame's XY plane, centred at its origin; parameter is the angle from
    /// `frame.x`.
    Circle {
        /// Placement; `z` is the circle normal.
        frame: Frame,
        /// Radius.
        radius: f64,
    },
    /// Ellipse in the frame's XY plane; `semi_axis_1` lies along `frame.x`.
    Ellipse {
        /// Placement; `z` is the ellipse normal.
        frame: Frame,
        /// Semi-axis along `frame.x`.
        semi_axis_1: f64,
        /// Semi-axis along `frame.y()`.
        semi_axis_2: f64,
    },
    /// A (possibly rational) B-spline.
    BSpline(BSplineCurve),
    /// A curve type this IR cannot represent yet; the edge keeps its vertices so the
    /// topology survives, and the importer records a warning.
    Unsupported {
        /// Source entity type, e.g. `OFFSET_CURVE_3D`.
        type_name: String,
    },
}

/// The unbounded geometry a face lies on.
#[derive(Debug, Clone, PartialEq)]
pub enum Surface {
    /// Plane through `frame.origin` with normal `frame.z`.
    Plane {
        /// Placement.
        frame: Frame,
    },
    /// Cylinder around `frame.z` through `frame.origin`.
    Cylinder {
        /// Placement.
        frame: Frame,
        /// Radius.
        radius: f64,
    },
    /// Cone with apex direction `frame.z`; `radius` is measured in the plane through
    /// `frame.origin`, and the surface widens along `+frame.z` by `semi_angle`.
    Cone {
        /// Placement.
        frame: Frame,
        /// Radius at the frame origin (may be zero for an apex).
        radius: f64,
        /// Half-angle in radians, in (0, π/2).
        semi_angle: f64,
    },
    /// Sphere centred at `frame.origin`.
    Sphere {
        /// Placement.
        frame: Frame,
        /// Radius.
        radius: f64,
    },
    /// Torus around `frame.z` centred at `frame.origin`.
    Torus {
        /// Placement.
        frame: Frame,
        /// Distance from the axis to the tube centre.
        major_radius: f64,
        /// Tube radius.
        minor_radius: f64,
    },
    /// A (possibly rational) B-spline surface.
    BSpline(BSplineSurface),
    /// Extrusion of `curve` along `direction` (unit) — STEP `SURFACE_OF_LINEAR_EXTRUSION`
    /// with the vector magnitude folded into parameterisation.
    LinearExtrusion {
        /// Profile curve.
        curve: CurveId,
        /// Unit sweep direction.
        direction: Vector3,
    },
    /// Revolution of `curve` about the axis through `axis_origin` along `axis_direction`.
    Revolution {
        /// Profile curve.
        curve: CurveId,
        /// A point on the axis.
        axis_origin: Point3,
        /// Unit axis direction.
        axis_direction: Vector3,
    },
    /// A surface type this IR cannot represent yet; see [`Curve::Unsupported`].
    Unsupported {
        /// Source entity type.
        type_name: String,
    },
}

/// A bounded piece of a curve between two vertices.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// Start vertex (in the edge's own direction).
    pub start: VertexId,
    /// End vertex. Equal to `start` for a closed edge such as a full circle.
    pub end: VertexId,
    /// Geometry.
    pub curve: CurveId,
    /// Whether the edge runs in the curve's parameter direction.
    pub same_sense: bool,
}

/// A use of an edge in a loop, in the given direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrientedEdge {
    /// The edge.
    pub edge: EdgeId,
    /// `true` if the loop traverses the edge from `start` to `end`.
    pub forward: bool,
}

/// A closed boundary of a face.
#[derive(Debug, Clone, PartialEq)]
pub enum Loop {
    /// A cycle of oriented edges, each ending where the next starts.
    Edges(Vec<OrientedEdge>),
    /// A degenerate loop at a single vertex, e.g. a cone apex or sphere pole.
    Vertex(VertexId),
}

/// One boundary of a face, with STEP's orientation flag.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceBound {
    /// The loop.
    pub r#loop: Loop,
    /// `false` if the loop is used reversed.
    pub orientation: bool,
    /// Whether the source marked this as the outer bound (`FACE_OUTER_BOUND`).
    pub outer: bool,
}

/// A bounded region of a surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// Geometry.
    pub surface: SurfaceId,
    /// `true` if the face normal agrees with the surface normal.
    pub same_sense: bool,
    /// Boundaries; at most one is outer.
    pub bounds: Vec<FaceBound>,
    /// Face name, if any.
    pub name: String,
    /// Display colour, if the source styled this face.
    pub color: Option<Rgb>,
}

/// A display colour, linear components in `[0, 1]`.
pub type Rgb = [f64; 3];

/// A connected set of faces.
#[derive(Debug, Clone, PartialEq)]
pub struct Shell {
    /// Faces; `false` means the face is used with reversed orientation (STEP
    /// `ORIENTED_FACE`).
    pub faces: Vec<(FaceId, bool)>,
    /// Whether the shell encloses a volume.
    pub closed: bool,
}

/// What a body in a product is made of.
#[derive(Debug, Clone, PartialEq)]
pub enum SolidKind {
    /// A manifold solid: an outer closed shell plus void shells.
    Manifold {
        /// Outer boundary.
        outer: ShellId,
        /// Inner voids.
        voids: Vec<ShellId>,
    },
    /// Open or closed shells without a volume claim (STEP `SHELL_BASED_SURFACE_MODEL`).
    Surfaces {
        /// The shells.
        shells: Vec<ShellId>,
    },
}

/// A body.
#[derive(Debug, Clone, PartialEq)]
pub struct Solid {
    /// Body name.
    pub name: String,
    /// Topology.
    pub kind: SolidKind,
    /// Display colour, if the source styled this body.
    pub color: Option<Rgb>,
}

/// A part or sub-assembly: its own bodies plus placed child products.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Product {
    /// Product id (part number).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Bodies of this product, in the product's own coordinates.
    pub solids: Vec<SolidId>,
}

/// A placed instance of a child product inside a parent (STEP
/// `NEXT_ASSEMBLY_USAGE_OCCURRENCE` with its transformation).
#[derive(Debug, Clone, PartialEq)]
pub struct Occurrence {
    /// Assembly that contains the instance.
    pub parent: ProductId,
    /// Product being placed.
    pub child: ProductId,
    /// Maps child coordinates into parent coordinates.
    pub placement: Rigid3,
    /// Instance name.
    pub name: String,
}

/// A complete exact-geometry exchange model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BrepExchange {
    /// Curves.
    pub curves: Vec<Curve>,
    /// Surfaces.
    pub surfaces: Vec<Surface>,
    /// Vertex positions.
    pub vertices: Vec<Point3>,
    /// Edges.
    pub edges: Vec<Edge>,
    /// Faces.
    pub faces: Vec<Face>,
    /// Shells.
    pub shells: Vec<Shell>,
    /// Bodies.
    pub solids: Vec<Solid>,
    /// Products (parts and assemblies).
    pub products: Vec<Product>,
    /// Assembly structure.
    pub occurrences: Vec<Occurrence>,
}

macro_rules! adder {
    ($fn:ident, $field:ident, $ty:ty, $id:ident) => {
        /// Append and return its id.
        pub fn $fn(&mut self, value: $ty) -> $id {
            self.$field.push(value);
            $id((self.$field.len() - 1) as u32)
        }
    };
}

impl BrepExchange {
    adder!(add_curve, curves, Curve, CurveId);
    adder!(add_surface, surfaces, Surface, SurfaceId);
    adder!(add_vertex, vertices, Point3, VertexId);
    adder!(add_edge, edges, Edge, EdgeId);
    adder!(add_face, faces, Face, FaceId);
    adder!(add_shell, shells, Shell, ShellId);
    adder!(add_solid, solids, Solid, SolidId);
    adder!(add_product, products, Product, ProductId);

    /// Products that are not the child of any occurrence (the assembly roots).
    pub fn root_products(&self) -> Vec<ProductId> {
        (0..self.products.len() as u32)
            .map(ProductId)
            .filter(|p| !self.occurrences.iter().any(|o| o.child == *p))
            .collect()
    }

    /// Check that every id refers to an existing entity and that edge loops are connected
    /// (each oriented edge ends at the vertex where the next begins). Returns a description
    /// of the first problem found.
    pub fn validate(&self) -> Result<(), String> {
        let check = |what: &str, i: usize, len: usize| {
            if i < len {
                Ok(())
            } else {
                Err(format!("{what} {i} out of range ({len})"))
            }
        };
        for (i, s) in self.surfaces.iter().enumerate() {
            if let Surface::LinearExtrusion { curve, .. } | Surface::Revolution { curve, .. } = s {
                check("curve", curve.index(), self.curves.len())
                    .map_err(|e| format!("surface {i}: {e}"))?;
            }
        }
        for (i, e) in self.edges.iter().enumerate() {
            check("vertex", e.start.index(), self.vertices.len())
                .and(check("vertex", e.end.index(), self.vertices.len()))
                .and(check("curve", e.curve.index(), self.curves.len()))
                .map_err(|m| format!("edge {i}: {m}"))?;
        }
        for (i, f) in self.faces.iter().enumerate() {
            check("surface", f.surface.index(), self.surfaces.len())
                .map_err(|m| format!("face {i}: {m}"))?;
            for b in &f.bounds {
                match &b.r#loop {
                    Loop::Vertex(v) => check("vertex", v.index(), self.vertices.len())
                        .map_err(|m| format!("face {i}: {m}"))?,
                    Loop::Edges(edges) => {
                        for oe in edges {
                            check("edge", oe.edge.index(), self.edges.len())
                                .map_err(|m| format!("face {i}: {m}"))?;
                        }
                        let ends = |oe: &OrientedEdge| {
                            let e = &self.edges[oe.edge.index()];
                            if oe.forward {
                                (e.start, e.end)
                            } else {
                                (e.end, e.start)
                            }
                        };
                        for (k, oe) in edges.iter().enumerate() {
                            let next = &edges[(k + 1) % edges.len()];
                            if ends(oe).1 != ends(next).0 {
                                return Err(format!("face {i}: loop is not connected at edge {k}"));
                            }
                        }
                    }
                }
            }
        }
        for (i, s) in self.shells.iter().enumerate() {
            for (f, _) in &s.faces {
                check("face", f.index(), self.faces.len())
                    .map_err(|m| format!("shell {i}: {m}"))?;
            }
        }
        for (i, s) in self.solids.iter().enumerate() {
            let shells: Vec<ShellId> = match &s.kind {
                SolidKind::Manifold { outer, voids } => std::iter::once(*outer)
                    .chain(voids.iter().copied())
                    .collect(),
                SolidKind::Surfaces { shells } => shells.clone(),
            };
            for sh in shells {
                check("shell", sh.index(), self.shells.len())
                    .map_err(|m| format!("solid {i}: {m}"))?;
            }
        }
        for (i, p) in self.products.iter().enumerate() {
            for s in &p.solids {
                check("solid", s.index(), self.solids.len())
                    .map_err(|m| format!("product {i}: {m}"))?;
            }
        }
        for (i, o) in self.occurrences.iter().enumerate() {
            check("product", o.parent.index(), self.products.len())
                .and(check("product", o.child.index(), self.products.len()))
                .map_err(|m| format!("occurrence {i}: {m}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_orthonormalizes_and_round_trips_through_rigid() {
        let f = Frame::new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 2.0),
            Some(Vector3::new(1.0, 0.0, 1.0)),
        )
        .unwrap();
        assert!((f.x - Vector3::x()).norm() < 1e-12);
        assert!((f.y() - Vector3::y()).norm() < 1e-12);
        let back = Frame::from_rigid(&f.to_rigid());
        assert!((back.origin - f.origin).norm() < 1e-12);
        assert!((back.z - f.z).norm() < 1e-12 && (back.x - f.x).norm() < 1e-12);
        assert!(Frame::new(Point3::origin(), Vector3::zeros(), None).is_none());
        // Reference direction parallel to the axis: an arbitrary perpendicular is chosen.
        let g = Frame::new(Point3::origin(), Vector3::x(), Some(Vector3::x())).unwrap();
        assert!(g.x.dot(&g.z).abs() < 1e-12 && (g.x.norm() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn validate_catches_disconnected_loops() {
        let mut b = BrepExchange::default();
        let v0 = b.add_vertex(Point3::origin());
        let v1 = b.add_vertex(Point3::new(1.0, 0.0, 0.0));
        let line = b.add_curve(Curve::Line {
            origin: Point3::origin(),
            direction: Vector3::x(),
        });
        let e = b.add_edge(Edge {
            start: v0,
            end: v1,
            curve: line,
            same_sense: true,
        });
        let plane = b.add_surface(Surface::Plane {
            frame: Frame::world(),
        });
        let oe = |forward| OrientedEdge { edge: e, forward };
        b.add_face(Face {
            surface: plane,
            same_sense: true,
            bounds: vec![FaceBound {
                r#loop: Loop::Edges(vec![oe(true), oe(false)]),
                orientation: true,
                outer: true,
            }],
            name: String::new(),
            color: None,
        });
        assert!(b.validate().is_ok());
        b.faces[0].bounds[0].r#loop = Loop::Edges(vec![oe(true), oe(true)]);
        assert!(b.validate().unwrap_err().contains("not connected"));
    }
}
