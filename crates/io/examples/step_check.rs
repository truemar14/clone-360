//! Import a STEP file into kernel bodies, report their validity and volume, and export
//! them again: `cargo run -p c360-io --example step_check -- in.step [out.step]`.
use c360_kernel::{ModelingKernel, RustKernel};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let doc = c360_io::import(&args[1]).expect("import");
    for w in &doc.warnings {
        println!("warning: {w}");
    }
    let r = c360_io::step::bodies_from_document(&doc);
    for w in &r.warnings {
        println!("warning: {w}");
    }
    let kernel = RustKernel::default();
    let mut total = 0.0;
    for b in &r.bodies {
        let issues = kernel.check(&b.solid);
        let mp = kernel.mass_properties(&b.solid, Default::default());
        match &mp {
            Ok(m) => total += m.volume,
            Err(e) => println!("{}: mass properties failed: {e}", b.name),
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
