//! Import a STEP file into kernel bodies, report their validity and volume, and export
//! them again: `cargo run -p c360-io --example step_check -- in.step [out.step]`.
use c360_kernel::{ModelingKernel, RustKernel};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let start = std::time::Instant::now();
    let doc = c360_io::import(&args[1]).expect("import");
    println!("read: {:.2?}", start.elapsed());
    for w in &doc.warnings {
        println!("warning: {w}");
    }
    let r = c360_io::step::bodies_from_document(&doc);
    println!("converted: {:.2?}", start.elapsed());
    if std::env::var_os("QUICK").is_some() {
        for w in &r.warnings {
            println!("warning: {w}");
        }
        println!("bodies: {}", r.bodies.len());
        return;
    }
    for w in &r.warnings {
        println!("warning: {w}");
    }
    let kernel = RustKernel;
    let mut total = 0.0;
    for b in &r.bodies {
        let issues = kernel.check(&b.solid);
        let mp = kernel.mass_properties(&b.solid, Default::default());
        match &mp {
            Ok(m) => total += m.volume,
            Err(e) => {
                println!("{}: mass properties failed: {e}", b.name);
                let text = e.to_string();
                if let Some(k) = text.split("Face#").nth(1).and_then(|r| {
                    r.split(|c: char| !c.is_ascii_digit())
                        .next()?
                        .parse::<usize>()
                        .ok()
                }) && let Some((fid, f)) = b.solid.faces().nth(k)
                {
                    let kind = match &f.surface {
                        Some(s) if s.as_nurbs().is_some() => "nurbs".to_string(),
                        Some(s) => format!("{s:?}").chars().take(12).collect(),
                        None => "none".into(),
                    };
                    println!("    tess face {fid:?} {kind} loops={}", f.loops.len());
                }
            }
        }
        println!(
            "BODY {} faces={} issues={} volume={:?}",
            b.name,
            b.solid.face_count(),
            issues.len(),
            mp.map(|m| m.volume)
        );
        for i in issues.iter().take(5) {
            println!("  issue: {i:?}");
            if let c360_kernel::ValidityIssue::WrongLoopWinding { face, .. } = i {
                let f = b.solid.face(*face);
                let kind = match &f.surface {
                    Some(s) if s.as_nurbs().is_some() => "nurbs".to_string(),
                    Some(s) => format!("{:?}", s).chars().take(12).collect(),
                    None => "none".into(),
                };
                println!(
                    "    face {kind} loops={} same_sense={}",
                    f.loops.len(),
                    f.same_sense
                );
            }
        }
    }
    println!("TOTAL volume={total:.9}");
    if let Some(out) = args.get(2) {
        let bodies: Vec<(&str, &c360_topology::Solid)> = r
            .bodies
            .iter()
            .map(|b| (b.name.as_str(), &b.solid))
            .collect();
        let doc = c360_io::step::document_from_bodies(&doc.name, &bodies).expect("bodies");
        c360_io::export(out, &doc).expect("export");
    }
}
