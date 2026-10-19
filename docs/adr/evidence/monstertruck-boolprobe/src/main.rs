//! Port of ../truck-boolprobe/src/main.rs
//! to monstertruck @ d2ad1ed. Same cases, same boolean tol (0.05), same
//! tessellation tol (0.005).
use monstertruck_meshing::prelude::*;
use monstertruck_modeling::*;
use monstertruck_solid as solid;
use monstertruck_solid::ShapeOpsError;
use monstertruck_topology::shell::ShellCondition;
use std::time::Instant;

fn cuboid(o: Point3, d: Vector3) -> Solid {
    let v = builder::vertex(o);
    let e: Edge = builder::extrude(&v, d.x * Vector3::unit_x());
    let f: Face = builder::extrude(&e, d.y * Vector3::unit_y());
    builder::extrude(&f, d.z * Vector3::unit_z())
}

/// truck's `rsweep(.., Rad(7.0), 4)` (angle > 2pi => closed) == `SweepAngle::Closed`.
fn cylinder_z(c: Point3, r: f64, h: f64) -> Solid {
    let v = builder::vertex(c + Vector3::new(r, 0.0, 0.0));
    let w: Wire = builder::revolve(&v, c, Vector3::unit_z(), builder::SweepAngle::Closed, 4);
    let f: Face = builder::try_attach_plane(&[w]).unwrap();
    builder::extrude(&f, Vector3::unit_z() * h)
}
fn cylinder_x(c: Point3, r: f64, h: f64) -> Solid {
    let v = builder::vertex(c + Vector3::new(0.0, 0.0, r));
    let w: Wire = builder::revolve(&v, c, Vector3::unit_x(), builder::SweepAngle::Closed, 4);
    let f: Face = builder::try_attach_plane(&[w]).unwrap();
    builder::extrude(&f, Vector3::unit_x() * h)
}

fn mesh_volume(s: &Solid) -> f64 {
    let mut mesh = s.triangulation(0.005).to_polygon();
    mesh.put_together_same_attrs(TOLERANCE * 10.0);
    mesh.volume()
}

fn step_roundtrip(s: &Solid) -> Option<(usize, std::result::Result<Option<String>, &'static str>)> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        use monstertruck_io::step::save::{CompleteStepDisplay, StepHeaderDescriptor, StepModel};
        let c = s.compress();
        let txt = CompleteStepDisplay::new(StepModel::from(&c), StepHeaderDescriptor::default()).to_string();
        let rt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let table = match monstertruck_io::step::load::Table::from_step(&txt) {
                Ok(t) => t,
                Err(e) => return Some(format!("parse ERR {e:?}")),
            };
            let sb = table.manifold_solid_brep.values().next()?;
            match table.to_compressed_solid(sb) {
                Ok(cs) => {
                    let ne = cs.boundaries[0].edges.len();
                    let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        monstertruck_topology::Solid::extract(cs).is_ok()
                    }))
                    .unwrap_or(false);
                    Some(format!(
                        "reimport edges={ne} (orig {}) extract_ok={ok}",
                        c.boundaries[0].edges.len()
                    ))
                }
                Err(e) => Some(format!("reimport ERR {e:?}")),
            }
        }));
        (txt.len(), rt.map_err(|_| "panic"))
    }))
    .ok()
}

fn describe(name: &str, s: &Solid, expect_vol: f64, dt: std::time::Duration) {
    let conds: Vec<_> = s.boundaries().iter().map(|sh| sh.shell_condition()).collect();
    let nfaces: usize = s.boundaries().iter().map(|sh| sh.len()).sum();
    let vol = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| mesh_volume(s)));
    let closed = conds.iter().all(|c| *c == ShellCondition::Closed);
    let step = step_roundtrip(s);
    println!(
        "[{name}] OK in {dt:?}: shells={} faces={nfaces} closed={closed} conds={conds:?} mesh_vol={} expected~{expect_vol:.4} step={:?}",
        conds.len(),
        match vol { Ok(v) => format!("{v:.4}"), Err(_) => "PANIC".into() },
        step
    );
}

fn report(name: &str, expect_vol: f64, f: impl FnOnce() -> std::result::Result<Solid, ShapeOpsError>) {
    let t = Instant::now();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    let dt = t.elapsed();
    match res {
        Err(_) => println!("[{name}] PANIC after {dt:?}"),
        Ok(Err(e)) => println!("[{name}] ERR after {dt:?}: {e:?}"),
        Ok(Ok(s)) => describe(name, &s, expect_vol, dt),
    }
}

fn main() {
    let tol = 0.05;
    let pi = std::f64::consts::PI;
    report("cube - cyl (through)", 1.0 - pi * 0.04, || {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut cyl = cylinder_z(Point3::new(0.5, 0.5, -0.5), 0.2, 2.0);
        cyl.not();
        solid::and(&cube, &cyl, tol)
    });
    report("cube - cyl (blind)", 1.0 - pi * 0.04 * 0.5, || {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut cyl = cylinder_z(Point3::new(0.5, 0.5, 0.5), 0.2, 1.0);
        cyl.not();
        solid::and(&cube, &cyl, tol)
    });
    let r = 0.3f64;
    let steinmetz = 16.0 / 3.0 * r.powi(3);
    report("cylZ ∪ cylX (perpendicular, equal r)", 2.0 * pi * r * r * 2.0 - steinmetz, || {
        let a = cylinder_z(Point3::new(0.0, 0.0, -1.0), r, 2.0);
        let b = cylinder_x(Point3::new(-1.0, 0.0, 0.0), r, 2.0);
        solid::or(&a, &b, tol)
    });
    // Expected: 2π(0.3² + 0.2²) − 8∫₀^0.2 √(0.04−x²)√(0.09−x²) dx ≈ 0.7459.
    report("cylZ ∪ cylX (perpendicular, r 0.3/0.2)", 0.7459, || {
        let a = cylinder_z(Point3::new(0.0, 0.0, -1.0), 0.3, 2.0);
        let b = cylinder_x(Point3::new(-1.0, 0.0, 0.0), 0.2, 2.0);
        solid::or(&a, &b, tol)
    });
    report("cube ∩ cube (general)", 0.125, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cuboid(Point3::new(0.5, 0.5, 0.5), Vector3::new(1.0, 1.0, 1.0));
        solid::and(&a, &b, tol)
    });
    report("cube ∪ cube (general)", 1.875, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cuboid(Point3::new(0.5, 0.5, 0.5), Vector3::new(1.0, 1.0, 1.0));
        solid::or(&a, &b, tol)
    });
    report("cube ∪ cube (coplanar faces, shift x)", 1.5, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cuboid(Point3::new(0.5, 0.0, 0.0), Vector3::new(1.0, 1.0, 1.0));
        solid::or(&a, &b, tol)
    });
    report("cube - cube (coplanar top face)", 0.875, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut b = cuboid(Point3::new(0.5, 0.5, 0.5), Vector3::new(1.0, 1.0, 0.5));
        b.not();
        solid::and(&a, &b, tol)
    });
    report("cube ∪ cube (touching face)", 2.0, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cuboid(Point3::new(1.0, 0.0, 0.0), Vector3::new(1.0, 1.0, 1.0));
        solid::or(&a, &b, tol)
    });
    report("chained: (cube - cyl) - small cube", 1.0 - pi * 0.04 - 0.008, || {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut cyl = cylinder_z(Point3::new(0.5, 0.5, -0.5), 0.2, 2.0);
        cyl.not();
        let r1 = solid::and(&cube, &cyl, tol)?;
        let mut c2 = cuboid(Point3::new(-0.1, -0.1, 0.8), Vector3::new(0.3, 0.3, 0.5));
        c2.not();
        solid::and(&r1, &c2, tol)
    });
    report("cube ∪ cyl tangent to face", 1.0 + pi * 0.09 * 0.5, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cylinder_z(Point3::new(1.3, 0.5, 0.2), 0.3, 0.5);
        solid::or(&a, &b, tol)
    });
    // extra (monstertruck-only API): explicit difference()
    report("difference(cube, cyl) [mt-only API]", 1.0 - pi * 0.04, || {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let cyl = cylinder_z(Point3::new(0.5, 0.5, -0.5), 0.2, 2.0);
        solid::difference(&cube, &cyl, tol)
    });

    // 9 feature on top of a boolean result: extrude the top face of the punched cube
    {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut cyl = cylinder_z(Point3::new(0.5, 0.5, -0.5), 0.2, 2.0);
        cyl.not();
        match solid::and(&cube, &cyl, tol) {
            Err(e) => println!("[extrude face of boolean result] boolean ERR {e:?}"),
            Ok(r1) => {
                let top = r1.boundaries()[0]
                    .face_iter()
                    .find(|f| {
                        matches!(f.surface(), Surface::Plane(_))
                            && f.vertex_iter().all(|v| (v.point().z - 1.0).abs() < 1e-6)
                    })
                    .cloned();
                match top {
                    None => println!("[extrude face of boolean result] top face not found"),
                    Some(top) => {
                        let kinds: Vec<_> = top
                            .edge_iter()
                            .map(|e| match e.curve() {
                                Curve::Line(_) => "Line",
                                Curve::BsplineCurve(_) => "Bspline",
                                Curve::NurbsCurve(_) => "Nurbs",
                                Curve::ParameterCurve(_) => "Parameter",
                                Curve::IntersectionCurve(_) => "Intersection",
                            })
                            .collect();
                        let t = Instant::now();
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let s: Solid = builder::extrude(&top, Vector3::unit_z() * 0.5);
                            let n = s.boundaries()[0].len();
                            let cond = s.boundaries()[0].shell_condition();
                            let v = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| mesh_volume(&s)));
                            (n, cond, v.map(|v| format!("{v:.4}")).unwrap_or("PANIC".into()))
                        }));
                        println!(
                            "[extrude face of boolean result] top-face edge kinds={kinds:?} extrude -> {:?} (expected vol~{:.4}) in {:?}",
                            r.map_err(|_| "PANIC"),
                            0.5 * (1.0 - pi * 0.04),
                            t.elapsed()
                        );
                    }
                }
            }
        }
    }

    // fillet probes
    fillet_probe("fillet r=0.1 on cube edge", 1.0 - (1.0 - pi / 4.0) * 0.01, || {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut shell = cube.boundaries()[0].clone();
        // pick the edge along x at y=0,z=0
        let edge = shell
            .edge_iter()
            .find(|e| {
                let (a, b) = (e.front().point(), e.back().point());
                a.y.abs() < 1e-9 && a.z.abs() < 1e-9 && b.y.abs() < 1e-9 && b.z.abs() < 1e-9
            })
            .unwrap();
        fillet_edges(&mut shell, &[edge], Some(&FilletOptions::constant(0.1))).map(|_| shell)
    });
    fillet_probe("fillet r=0.05 on hole rim of (cube - cyl)", 0.0, || {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut cyl = cylinder_z(Point3::new(0.5, 0.5, -0.5), 0.2, 2.0);
        cyl.not();
        let r1 = solid::and(&cube, &cyl, tol).expect("boolean");
        let mut shell = r1.boundaries()[0].clone();
        let rim: Vec<_> = shell
            .edge_iter()
            .filter(|e| {
                let (a, b) = (e.front().point(), e.back().point());
                (a.z - 1.0).abs() < 1e-6 && (b.z - 1.0).abs() < 1e-6 && ((a.x - 0.5).powi(2) + (a.y - 0.5).powi(2)).sqrt() < 0.3
            })
            .collect();
        let mut seen = std::collections::HashSet::new();
        let rim: Vec<_> = rim.into_iter().filter(|e| seen.insert(e.id())).collect();
        println!("  rim edges selected (dedup by EdgeId): {}", rim.len());
        fillet_edges(&mut shell, &rim, Some(&FilletOptions::constant(0.05))).map(|_| shell)
    });
}

fn fillet_probe(name: &str, expect_vol: f64, f: impl FnOnce() -> std::result::Result<Shell, FilletError>) {
    let t = Instant::now();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    let dt = t.elapsed();
    match res {
        Err(_) => println!("[{name}] PANIC after {dt:?}"),
        Ok(Err(e)) => println!("[{name}] ERR after {dt:?}: {e:?}"),
        Ok(Ok(shell)) => {
            let cond = shell.shell_condition();
            let n = shell.len();
            match Solid::try_new(vec![shell]) {
                Ok(s) => describe(name, &s, expect_vol, dt),
                Err(e) => println!("[{name}] fillet OK in {dt:?} faces={n} cond={cond:?} but Solid::try_new ERR {e:?}"),
            }
        }
    }
}
