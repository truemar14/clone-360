//! Read a STEP file and write it back: `cargo run -p c360-step --example step_roundtrip -- in.step out.step [ap214]`.
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&args[1]).expect("read");
    let r = c360_step::read_step_str(&text).expect("parse");
    eprintln!(
        "{}: {} products, {} solids, {} faces, {} occurrences, unit {:?}, warnings {:?}",
        r.name,
        r.brep.products.len(),
        r.brep.solids.len(),
        r.brep.faces.len(),
        r.brep.occurrences.len(),
        r.length_unit_mm,
        r.warnings
    );
    let schema = if args.get(3).is_some_and(|s| s == "ap214") {
        c360_step::Schema::Ap214
    } else {
        c360_step::Schema::Ap242
    };
    let out = c360_step::write_step_string(
        &r.brep,
        &c360_step::WriteOptions {
            schema,
            name: r.name.clone(),
            ..Default::default()
        },
    )
    .expect("write");
    std::fs::write(&args[2], out).expect("write file");
}
