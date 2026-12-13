//! STEP import and export end to end: STEP text → exchange model → kernel bodies → STEP.

use std::f64::consts::PI;

use c360_core_math::{Point3, Vector3};
use c360_io::brep::*;
use c360_io::step::{bodies_from_document, document_from_bodies};
use c360_io::{ExchangeDocument, ExportOptions, Exporter, ImportOptions, Importer, StepSchema};
use c360_kernel::{ModelingKernel, Primitive, RustKernel};

fn frame(o: [f64; 3], z: [f64; 3], x: [f64; 3]) -> Frame {
    Frame::new(
        Point3::new(o[0], o[1], o[2]),
        Vector3::new(z[0], z[1], z[2]),
        Some(Vector3::new(x[0], x[1], x[2])),
    )
    .unwrap()
}

fn world() -> Frame {
    Frame::world()
}

/// Write `doc` as STEP and read it back.
fn through_step(doc: &ExchangeDocument, schema: StepSchema) -> ExchangeDocument {
    let mut buf = std::io::Cursor::new(Vec::new());
    let opts = ExportOptions {
        step_schema: schema,
        ..Default::default()
    };
    c360_io::step::Step.export(doc, &mut buf, &opts).unwrap();
    buf.set_position(0);
    c360_io::step::Step
        .import(&mut buf, &ImportOptions::default())
        .unwrap()
}

/// Kernel bodies of a document, each checked for validity, and their total volume. The
/// kernel integrates over a tessellation, so curved volumes agree with the exact ones to
/// about 1e-6 relative.
fn volume(doc: &ExchangeDocument) -> f64 {
    let r = bodies_from_document(doc);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(!r.bodies.is_empty());
    let k = RustKernel::default();
    r.bodies
        .iter()
        .map(|b| {
            let issues = k.check(&b.solid);
            assert!(issues.is_empty(), "{}: {issues:?}", b.name);
            k.mass_properties(&b.solid, Default::default())
                .unwrap()
                .volume
        })
        .sum()
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs()
}

struct Builder {
    b: BrepExchange,
    faces: Vec<(FaceId, bool)>,
}

impl Builder {
    fn new() -> Self {
        Self {
            b: BrepExchange::default(),
            faces: Vec::new(),
        }
    }
    fn v(&mut self, p: [f64; 3]) -> VertexId {
        self.b.add_vertex(Point3::new(p[0], p[1], p[2]))
    }
    fn circle(&mut self, f: Frame, r: f64, v: VertexId) -> EdgeId {
        let c = self.b.add_curve(Curve::Circle {
            frame: f,
            radius: r,
        });
        self.b.add_edge(Edge {
            start: v,
            end: v,
            curve: c,
            same_sense: true,
        })
    }
    fn face(&mut self, s: Surface, same_sense: bool, loops: Vec<Loop>) {
        let surface = self.b.add_surface(s);
        let bounds = loops
            .into_iter()
            .map(|l| FaceBound {
                r#loop: l,
                orientation: true,
                outer: false,
            })
            .collect();
        let f = self.b.add_face(Face {
            surface,
            same_sense,
            bounds,
            name: String::new(),
            color: None,
        });
        self.faces.push((f, true));
    }
    fn doc(mut self) -> ExchangeDocument {
        let shell = self.b.add_shell(Shell {
            faces: self.faces,
            closed: true,
        });
        let s = self.b.add_solid(Solid {
            name: "Body".into(),
            kind: SolidKind::Manifold {
                outer: shell,
                voids: vec![],
            },
            color: None,
        });
        self.b.add_product(Product {
            id: "P".into(),
            name: "P".into(),
            description: String::new(),
            solids: vec![s],
        });
        ExchangeDocument {
            name: "P".into(),
            brep: self.b,
            ..Default::default()
        }
    }
}

fn oe(edge: EdgeId, forward: bool) -> OrientedEdge {
    OrientedEdge { edge, forward }
}

#[test]
fn seamless_cylinder_band_gets_a_seam() {
    // Two circles with their vertices at different angles, as Parasolid writes them.
    let mut m = Builder::new();
    let v0 = m.v([5.0, 0.0, 0.0]);
    let v1 = m.v([0.0, 5.0, 10.0]);
    let bottom = m.circle(world(), 5.0, v0);
    let top = m.circle(
        frame([0.0, 0.0, 10.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        5.0,
        v1,
    );
    m.face(
        Surface::Cylinder {
            frame: world(),
            radius: 5.0,
        },
        true,
        vec![
            Loop::Edges(vec![oe(bottom, true)]),
            Loop::Edges(vec![oe(top, false)]),
        ],
    );
    m.face(
        Surface::Plane { frame: world() },
        false,
        vec![Loop::Edges(vec![oe(bottom, false)])],
    );
    m.face(
        Surface::Plane {
            frame: frame([0.0, 0.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        },
        true,
        vec![Loop::Edges(vec![oe(top, true)])],
    );
    let doc = m.doc();
    let expected = PI * 25.0 * 10.0;
    assert!(close(volume(&doc), expected, 1e-6), "{}", volume(&doc));
    assert!(close(
        volume(&through_step(&doc, StepSchema::Ap242)),
        expected,
        1e-6
    ));
}

#[test]
fn spheres_and_tori_without_edges_are_closed() {
    let mut m = Builder::new();
    m.face(
        Surface::Sphere {
            frame: world(),
            radius: 3.0,
        },
        true,
        vec![],
    );
    let v = volume(&m.doc());
    assert!(close(v, 4.0 / 3.0 * PI * 27.0, 1e-5), "{v}");

    let mut m = Builder::new();
    m.face(
        Surface::Torus {
            frame: world(),
            major_radius: 10.0,
            minor_radius: 2.0,
        },
        true,
        vec![],
    );
    let v = volume(&through_step(&m.doc(), StepSchema::Ap214));
    assert!(close(v, 2.0 * PI * PI * 10.0 * 4.0, 1e-5), "{v}");
}

#[test]
fn caps_bounded_by_one_circle_get_a_seam_to_the_pole() {
    // Hemisphere: a sphere face bounded by the equator and a disc.
    let mut m = Builder::new();
    let v0 = m.v([3.0, 0.0, 0.0]);
    let eq = m.circle(world(), 3.0, v0);
    m.face(
        Surface::Sphere {
            frame: world(),
            radius: 3.0,
        },
        true,
        vec![Loop::Edges(vec![oe(eq, true)])],
    );
    m.face(
        Surface::Plane { frame: world() },
        false,
        vec![Loop::Edges(vec![oe(eq, false)])],
    );
    let v = volume(&m.doc());
    assert!(close(v, 2.0 / 3.0 * PI * 27.0, 1e-5), "{v}");

    // Cone: base circle plus a vertex loop at the apex.
    let mut m = Builder::new();
    let v0 = m.v([4.0, 0.0, 0.0]);
    let apex = m.v([0.0, 0.0, 6.0]);
    let base = m.circle(world(), 4.0, v0);
    m.face(
        Surface::Cone {
            frame: frame([0.0, 0.0, 6.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
            radius: 0.0,
            semi_angle: (4.0f64 / 6.0).atan(),
        },
        true,
        vec![Loop::Edges(vec![oe(base, true)]), Loop::Vertex(apex)],
    );
    m.face(
        Surface::Plane { frame: world() },
        false,
        vec![Loop::Edges(vec![oe(base, false)])],
    );
    let v = volume(&through_step(&m.doc(), StepSchema::Ap242));
    assert!(close(v, PI * 16.0 * 6.0 / 3.0, 1e-5), "{v}");
}

#[test]
fn kernel_primitives_round_trip_through_step() {
    let k = RustKernel::default();
    let tol = Default::default();
    let shapes = [
        Primitive::Box {
            frame: c360_core_math::Frame3::world(),
            size: Vector3::new(10.0, 20.0, 30.0),
        },
        Primitive::Cylinder {
            frame: c360_core_math::Frame3::world(),
            radius: 4.0,
            height: 7.0,
        },
        Primitive::Sphere {
            frame: c360_core_math::Frame3::world(),
            radius: 5.0,
        },
        Primitive::Torus {
            frame: c360_core_math::Frame3::world(),
            major_radius: 8.0,
            minor_radius: 2.0,
        },
    ];
    for p in shapes {
        let solid = k.primitive(&p, tol).unwrap().solid;
        let before = k.mass_properties(&solid, tol).unwrap().volume;
        let doc = document_from_bodies("Part", &[("Body", &solid)]).unwrap();
        for schema in [StepSchema::Ap214, StepSchema::Ap242] {
            let after = volume(&through_step(&doc, schema));
            assert!(close(after, before, 1e-9), "{p:?}: {after} vs {before}");
        }
    }
}

#[test]
fn units_and_assemblies() {
    // Two boxes, one placed by an assembly occurrence, written in inches.
    let k = RustKernel::default();
    let solid = k
        .primitive(
            &Primitive::Box {
                frame: c360_core_math::Frame3::world(),
                size: Vector3::new(25.4, 25.4, 25.4),
            },
            Default::default(),
        )
        .unwrap()
        .solid;
    let mut doc = document_from_bodies("Cube", &[("Cube", &solid)]).unwrap();
    let part = ProductId(0);
    let asm = doc.brep.add_product(Product {
        id: "ASM".into(),
        name: "Assembly".into(),
        description: String::new(),
        solids: vec![],
    });
    for (i, x) in [0.0, 100.0].into_iter().enumerate() {
        doc.brep.occurrences.push(Occurrence {
            parent: asm,
            child: part,
            placement: c360_core_math::Rigid3::translation(x, 0.0, 0.0),
            name: format!("Cube:{i}"),
        });
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    let opts = ExportOptions {
        unit: c360_io::LengthUnit::Inch,
        ..Default::default()
    };
    c360_io::step::Step.export(&doc, &mut buf, &opts).unwrap();
    let text = String::from_utf8(buf.get_ref().clone()).unwrap();
    assert!(text.contains("CONVERSION_BASED_UNIT('INCH'"));
    assert!(
        text.contains("CARTESIAN_POINT('',(1.,1.,1.))"),
        "coordinates in inches"
    );
    buf.set_position(0);
    let back = c360_io::step::Step
        .import(&mut buf, &ImportOptions::default())
        .unwrap();
    assert_eq!(back.source_unit, Some(c360_io::LengthUnit::Inch));
    assert_eq!(back.brep.occurrences.len(), 2);
    let r = bodies_from_document(&back);
    assert_eq!(r.bodies.len(), 2);
    let bb = r.bodies[1].solid.bounding_box();
    assert!(
        (bb.min.x - 100.0).abs() < 1e-9 && (bb.max.x - 125.4).abs() < 1e-9,
        "{bb:?}"
    );
    assert!(close(volume(&back), 2.0 * 25.4f64.powi(3), 1e-12));
    assert_eq!(r.bodies[0].name, "Cube");
    assert_eq!(r.bodies[1].name, "Cube (2)");
}

#[test]
fn colors_survive() {
    let k = RustKernel::default();
    let solid = k
        .primitive(
            &Primitive::Box {
                frame: c360_core_math::Frame3::world(),
                size: Vector3::new(1.0, 1.0, 1.0),
            },
            Default::default(),
        )
        .unwrap()
        .solid;
    let mut doc = document_from_bodies("Red", &[("Red", &solid)]).unwrap();
    doc.brep.solids[0].color = Some([1.0, 0.0, 0.0]);
    let back = through_step(&doc, StepSchema::Ap214);
    assert_eq!(back.brep.solids[0].color, Some([1.0, 0.0, 0.0]));
    let r = bodies_from_document(&back);
    assert_eq!(r.bodies[0].color, Some([1.0, 0.0, 0.0]));
}

#[test]
fn malformed_and_unsupported_input_is_an_error_not_a_panic() {
    let bad = [
        "",
        "ISO-10303-21;",
        "ISO-10303-21;HEADER;ENDSEC;DATA;#1=CARTESIAN_POINT('',(0.,0.));ENDSEC;END-ISO-10303-21;",
        "ISO-10303-21;HEADER;ENDSEC;DATA;#1=MANIFOLD_SOLID_BREP('',#2);ENDSEC;END-ISO-10303-21;",
        "ISO-10303-21;HEADER;ENDSEC;DATA;#1=MANIFOLD_SOLID_BREP('',#2);#2=CLOSED_SHELL('',(#3));#3=ADVANCED_FACE('',(),#4,.T.);#4=PLANE('',#5);ENDSEC;END-ISO-10303-21;",
    ];
    for text in bad {
        let r = c360_io::step::Step.import(
            &mut std::io::Cursor::new(text.as_bytes()),
            &ImportOptions::default(),
        );
        assert!(r.is_err(), "{text}");
    }
}
