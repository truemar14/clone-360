use std::time::Instant;
use truck_meshalgo::prelude::*;
use truck_modeling::*;
use truck_topology::shell::ShellCondition;

fn cuboid(o: Point3, d: Vector3) -> Solid {
    let v = builder::vertex(o);
    let e = builder::tsweep(&v, d.x * Vector3::unit_x());
    let f = builder::tsweep(&e, d.y * Vector3::unit_y());
    builder::tsweep(&f, d.z * Vector3::unit_z())
}

/// cylinder of radius r along `axis` (unit_x / unit_z) from base center `c`, length h
fn cylinder_z(c: Point3, r: f64, h: f64) -> Solid {
    let v = builder::vertex(c + Vector3::new(r, 0.0, 0.0));
    let w = builder::rsweep(&v, c, Vector3::unit_z(), Rad(7.0), 4);
    let f = builder::try_attach_plane(&[w]).unwrap();
    builder::tsweep(&f, Vector3::unit_z() * h)
}
fn cylinder_x(c: Point3, r: f64, h: f64) -> Solid {
    let v = builder::vertex(c + Vector3::new(0.0, 0.0, r));
    let w = builder::rsweep(&v, c, Vector3::unit_x(), Rad(7.0), 4);
    let f = builder::try_attach_plane(&[w]).unwrap();
    builder::tsweep(&f, Vector3::unit_x() * h)
}

fn report(name: &str, expect_vol: f64, f: impl FnOnce() -> Option<Solid>) {
    let t = Instant::now();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    let dt = t.elapsed();
    match res {
        Err(_) => println!("[{name}] PANIC after {dt:?}"),
        Ok(None) => println!("[{name}] returned None after {dt:?}"),
        Ok(Some(s)) => {
            let conds: Vec<_> = s.boundaries().iter().map(|sh| sh.shell_condition()).collect();
            let nfaces: usize = s.boundaries().iter().map(|sh| sh.len()).sum();
            let mut mesh = s.triangulation(0.005).to_polygon();
            mesh.put_together_same_attrs(TOLERANCE * 10.0);
            let vol = mesh.volume();
            let closed = conds.iter().all(|c| *c == ShellCondition::Closed);
            // STEP export
            let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                use truck_stepio::out;
                let c = s.compress();
                let repr = out::StepDesign::from_model(out::StepModel::from(&c));
                let txt = out::StepDisplay::new(out::StepHeaderDescriptor::default(), repr).to_string();
                // round trip
                let rt = std::panic::catch_unwind(|| {
                    let table = truck_stepio::r#in::Table::from_step(&txt)?;
                    let sb = table.manifold_solid_brep.values().next()?;
                    match table.to_compressed_solid(sb) {
                        Ok(cs) => {
                            let ne = cs.boundaries[0].edges.len();
                            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| truck_topology::Solid::extract(cs).is_ok())).unwrap_or(false);
                            Some(format!("reimport faces=? edges={ne} (orig {}) extract_ok={ok}", c.boundaries[0].edges.len()))
                        }
                        Err(e) => Some(format!("reimport ERR {e:?}")),
                    }
                });
                (txt.len(), rt.map_err(|_| "panic"))
            }));
            println!(
                "[{name}] OK in {dt:?}: shells={} faces={nfaces} closed={closed} conds={conds:?} mesh_vol={vol:.4} expected~{expect_vol:.4} step_bytes={:?}",
                conds.len(), step.ok()
            );
        }
    }
}

fn main() {
    let tol = 0.05;
    let pi = std::f64::consts::PI;
    // 1 cube minus cylinder (through hole)
    report("cube - cyl (through)", 1.0 - pi * 0.04, || {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut cyl = cylinder_z(Point3::new(0.5, 0.5, -0.5), 0.2, 2.0);
        cyl.not();
        truck_shapeops::and(&cube, &cyl, tol)
    });
    // 2 cube minus blind cylinder
    report("cube - cyl (blind)", 1.0 - pi * 0.04 * 0.5, || {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut cyl = cylinder_z(Point3::new(0.5, 0.5, 0.5), 0.2, 1.0);
        cyl.not();
        truck_shapeops::and(&cube, &cyl, tol)
    });
    // 3 cylinder ∪ cylinder perpendicular (cross pipes)
    let r = 0.3f64;
    let steinmetz = 16.0 / 3.0 * r.powi(3);
    report("cylZ ∪ cylX (perpendicular, equal r)", 2.0 * pi * r * r * 2.0 - steinmetz, || {
        let a = cylinder_z(Point3::new(0.0, 0.0, -1.0), r, 2.0);
        let b = cylinder_x(Point3::new(-1.0, 0.0, 0.0), r, 2.0);
        truck_shapeops::or(&a, &b, tol)
    });
    // Expected: 2π(0.3² + 0.2²) − 8∫₀^0.2 √(0.04−x²)√(0.09−x²) dx ≈ 0.7459.
    report("cylZ ∪ cylX (perpendicular, r 0.3/0.2)", 0.7459, || {
        let a = cylinder_z(Point3::new(0.0, 0.0, -1.0), 0.3, 2.0);
        let b = cylinder_x(Point3::new(-1.0, 0.0, 0.0), 0.2, 2.0);
        truck_shapeops::or(&a, &b, tol)
    });
    // 4 cube ∩ cube general position
    report("cube ∩ cube (general)", 0.125, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cuboid(Point3::new(0.5, 0.5, 0.5), Vector3::new(1.0, 1.0, 1.0));
        truck_shapeops::and(&a, &b, tol)
    });
    report("cube ∪ cube (general)", 1.875, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cuboid(Point3::new(0.5, 0.5, 0.5), Vector3::new(1.0, 1.0, 1.0));
        truck_shapeops::or(&a, &b, tol)
    });
    // 5 coplanar faces: cube shifted in x only (shares y=0,y=1,z=0,z=1 planes)
    report("cube ∪ cube (coplanar faces, shift x)", 1.5, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cuboid(Point3::new(0.5, 0.0, 0.0), Vector3::new(1.0, 1.0, 1.0));
        truck_shapeops::or(&a, &b, tol)
    });
    report("cube - cube (coplanar top face)", 0.875, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut b = cuboid(Point3::new(0.5, 0.5, 0.5), Vector3::new(1.0, 1.0, 0.5));
        b.not();
        truck_shapeops::and(&a, &b, tol)
    });
    // 6 face-touching cubes (shared face)
    report("cube ∪ cube (touching face)", 2.0, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cuboid(Point3::new(1.0, 0.0, 0.0), Vector3::new(1.0, 1.0, 1.0));
        truck_shapeops::or(&a, &b, tol)
    });
    // 7 boolean of a boolean result (chained): (cube - cyl) - cube
    report("chained: (cube - cyl) - small cube", 1.0 - pi * 0.04 - 0.008, || {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut cyl = cylinder_z(Point3::new(0.5, 0.5, -0.5), 0.2, 2.0);
        cyl.not();
        let r1 = truck_shapeops::and(&cube, &cyl, tol)?;
        let mut c2 = cuboid(Point3::new(-0.1, -0.1, 0.8), Vector3::new(0.3, 0.3, 0.5));
        c2.not();
        truck_shapeops::and(&r1, &c2, tol)
    });
    // 8 tangent cylinders (cylinder touching cube face tangentially)
    report("cube ∪ cyl tangent to face", 1.0 + pi * 0.09 * 0.5, || {
        let a = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let b = cylinder_z(Point3::new(1.3, 0.5, 0.2), 0.3, 0.5);
        truck_shapeops::or(&a, &b, tol)
    });

    // 9 feature on top of a boolean result: extrude the top face of the punched cube
    {
        let cube = cuboid(Point3::origin(), Vector3::new(1.0, 1.0, 1.0));
        let mut cyl = cylinder_z(Point3::new(0.5, 0.5, -0.5), 0.2, 2.0);
        cyl.not();
        let r1 = truck_shapeops::and(&cube, &cyl, tol).unwrap();
        let top = r1.boundaries()[0].face_iter().find(|f| {
            matches!(f.surface(), Surface::Plane(_)) && f.vertex_iter().all(|v| (v.point().z - 1.0).abs() < 1e-6)
        }).cloned();
        match top {
            None => println!("[extrude face of boolean result] top face not found"),
            Some(top) => {
                let kinds: Vec<_> = top.edge_iter().map(|e| match e.curve() { Curve::Line(_) => "Line", Curve::BSplineCurve(_) => "BSpline", Curve::NurbsCurve(_) => "Nurbs", Curve::IntersectionCurve(_) => "Intersection" }).collect();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let s: Solid = builder::tsweep(&top, Vector3::unit_z() * 0.5);
                    s.boundaries()[0].len()
                }));
                println!("[extrude face of boolean result] top-face edge kinds={kinds:?} tsweep -> {:?}", r.map_err(|_| "PANIC"));
            }
        }
    }
}
