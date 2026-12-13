//! Undoable edits of a sketch feature's stored definition.

use std::collections::BTreeSet;

use c360_model::regen::solve_sketch;
use c360_model::sketch::SketchData;
use c360_model::{Document, FeatureId, FeatureKind, ModelError, Regeneration};
use c360_sketch::SolveStatus;

/// Edit the stored definition of sketch `feature` as one undoable step named `label`.
///
/// `f` changes a copy of the sketch (and may add parameters to the document). The result
/// is solved before it is saved: an edit that would make a solved sketch unsolvable, add
/// a redundant or conflicting constraint, or add a constraint the solver rejects is
/// refused and leaves the document unchanged. Solved positions are written back so the
/// stored sketch matches what is shown, and parameters of dimensions the edit removed are
/// deleted.
pub fn edit_sketch<T>(
    doc: &mut Document,
    regen: &Regeneration,
    feature: FeatureId,
    label: &str,
    f: impl FnOnce(&mut Document, &mut SketchData) -> Result<T, String>,
) -> Result<T, String> {
    let before = regen
        .sketches
        .get(&feature)
        .ok_or("The sketch did not compute; fix the errors before it in the timeline")?;
    let frame = before.frame;
    let was_solved = before.report.status == SolveStatus::Solved;
    let blamed_before = before.report.redundant.len() + before.report.conflicting.len();
    let problems_before = before.problems.len();
    let node = doc.feature(feature).ok_or("The sketch no longer exists")?;
    let mut stored = node.feature.clone();
    let FeatureKind::Sketch(original) = &stored.kind else {
        return Err("This feature is not a sketch".into());
    };
    let mut data = original.clone();
    let params_before: BTreeSet<_> = data.parameters().into_iter().collect();
    doc.transaction(label, |doc| {
        let value = f(doc, &mut data).map_err(ModelError::Invalid)?;
        // Check the edit against projected edges where the model has them now, as shown;
        // writing back then stores those positions.
        if let Some(moved) = regen.update_projections(&data, &frame, &mut Vec::new()) {
            data = moved;
        }
        let values: Vec<Option<f64>> = data
            .dimensions
            .iter()
            .map(|d| doc.parameter_value(d.param).ok())
            .collect();
        let solved = solve_sketch(feature, &data, frame, &values);
        if solved.problems.len() > problems_before {
            let problem = solved.problems.last().cloned().unwrap_or_default();
            return Err(ModelError::Invalid(format!("Not applied: {problem}")));
        }
        let blamed = solved.report.redundant.len() + solved.report.conflicting.len();
        if (was_solved && solved.report.status != SolveStatus::Solved) || blamed > blamed_before {
            let mut names: Vec<&str> = solved
                .report
                .conflicting
                .iter()
                .chain(&solved.report.redundant)
                .filter_map(|c| solved.sketch.constraint(*c))
                .map(|c| c.name())
                .collect();
            names.dedup();
            let detail = if names.is_empty() {
                String::new()
            } else {
                format!(" ({})", names.join(", "))
            };
            return Err(ModelError::Invalid(format!(
                "Not applied: it would over-constrain the sketch{detail}"
            )));
        }
        // A sketch that does not solve keeps the positions the edit gave it.
        if solved.report.status == SolveStatus::Solved {
            solved.write_back(&mut data);
        }
        let params_after: BTreeSet<_> = data.parameters().into_iter().collect();
        stored.kind = FeatureKind::Sketch(data);
        doc.update_feature(feature, stored)?;
        for p in params_before.difference(&params_after) {
            // Shared with another feature: it stays.
            let _ = doc.delete_parameter(*p);
        }
        Ok(value)
    })
    .map_err(|e| e.to_string())
}

/// Format a length in mm as an expression the document reads the same in any unit.
pub fn length_expression(mm: f64) -> String {
    format!("{} mm", trim(mm, 3))
}

/// Format an angle in radians as a degree expression.
pub fn angle_expression(radians: f64) -> String {
    format!("{} deg", trim(radians.to_degrees(), 2))
}

fn trim(value: f64, decimals: usize) -> String {
    let s = format!("{value:.decimals$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_kernel::RustKernel;
    use c360_model::naming::OriginPlane;
    use c360_model::sketch::{DimensionKind, SketchConstraint, SketchDimension};
    use c360_model::{Feature, PlaneRef, regenerate};

    fn sketch_doc() -> (Document, FeatureId, Vec<c360_model::SketchEntityId>) {
        let mut doc = Document::new();
        let mut data = SketchData::new(PlaneRef::Origin {
            component: doc.root_component(),
            plane: OriginPlane::XY,
        });
        let lines = data.add_rectangle([0.0, 0.0], [40.0, 20.0]);
        let id = doc
            .add_feature(Feature {
                name: String::new(),
                component: doc.root_component(),
                kind: FeatureKind::Sketch(data),
            })
            .unwrap();
        (doc, id, lines)
    }

    #[test]
    fn redundant_constraints_are_refused() {
        let (mut doc, id, lines) = sketch_doc();
        let regen = regenerate(&doc, &RustKernel);
        edit_sketch(&mut doc, &regen, id, "Horizontal", |_, d| {
            d.constraints.push(SketchConstraint::Horizontal(lines[0]));
            Ok(())
        })
        .unwrap();
        let regen = regenerate(&doc, &RustKernel);
        let revision = doc.revision();
        let err = edit_sketch(&mut doc, &regen, id, "Horizontal", |_, d| {
            d.constraints.push(SketchConstraint::Horizontal(lines[0]));
            Ok(())
        })
        .unwrap_err();
        assert!(err.contains("over-constrain"), "{err}");
        assert_eq!(doc.revision(), revision + 1, "rolled back");
        assert_eq!(doc.history().undo_label(), Some("Horizontal"));
    }

    #[test]
    fn dimensions_move_geometry_and_their_parameters_go_with_them() {
        let (mut doc, id, lines) = sketch_doc();
        let regen = regenerate(&doc, &RustKernel);
        edit_sketch(&mut doc, &regen, id, "Dimension", |doc, d| {
            let param = doc.length("55 mm").map_err(|e| e.to_string())?;
            d.dimensions.push(SketchDimension {
                kind: DimensionKind::Length(lines[0]),
                param,
            });
            Ok(())
        })
        .unwrap();
        let FeatureKind::Sketch(data) = &doc.feature(id).unwrap().feature.kind else {
            unreachable!()
        };
        let c360_model::sketch::SketchCurve::Line { start, end } =
            data.curve(lines[0]).unwrap().clone()
        else {
            unreachable!()
        };
        let (a, b) = (data.point(start).unwrap(), data.point(end).unwrap());
        assert!(((b - a).norm() - 55.0).abs() < 1e-6, "written back");
        assert_eq!(doc.parameters().len(), 1);

        let regen = regenerate(&doc, &RustKernel);
        edit_sketch(&mut doc, &regen, id, "Delete", |_, d| {
            d.remove(&[lines[0]]);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            doc.parameters().len(),
            0,
            "the dimension's parameter is gone"
        );
    }

    #[test]
    fn expressions_read_back_in_any_unit() {
        assert_eq!(length_expression(12.5), "12.5 mm");
        assert_eq!(length_expression(40.0), "40 mm");
        assert_eq!(angle_expression(std::f64::consts::FRAC_PI_2), "90 deg");
    }
}
