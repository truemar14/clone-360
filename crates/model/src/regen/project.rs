//! Project: body edges drawn into a sketch, kept in step with the model.

use std::f64::consts::TAU;

use c360_core_math::{Frame3, Point3};
use c360_topology::geom::EdgeCurve;
use c360_topology::{EdgeId, Solid};

use super::{Regen, Regeneration};
use crate::sketch::{ProjectedCurve, SketchData};

/// Where edge `edge` of `solid` lands on the sketch plane `frame`, projecting along the
/// plane's normal. Straight edges and circles parallel to the plane can be projected.
pub fn project_edge(solid: &Solid, edge: EdgeId, frame: &Frame3) -> Result<ProjectedCurve, String> {
    let e = solid.edge(edge);
    let at = |p: Point3| {
        let l = frame.to_local(&p);
        [l.x, l.y]
    };
    let (t0, t1) = (e.t_start, e.t_end);
    match &e.curve {
        EdgeCurve::Line(_) => {
            let (start, end) = (at(e.curve.point_at(t0)), at(e.curve.point_at(t1)));
            if (start[0] - end[0]).hypot(start[1] - end[1]) < 1e-9 {
                return Err("The edge is square to the sketch and projects to a point".into());
            }
            Ok(ProjectedCurve::Line { start, end })
        }
        EdgeCurve::Circle(c) => {
            let facing = c.frame.z.dot(&frame.z);
            if facing.abs() < 1.0 - 1e-9 {
                return Err(
                    "Circles that are not parallel to the sketch can't be projected yet".into(),
                );
            }
            let center = at(c.frame.origin);
            if (t1 - t0).abs() >= TAU - 1e-9 {
                return Ok(ProjectedCurve::Circle {
                    center,
                    radius: c.radius,
                });
            }
            // The edge runs counter-clockwise about the circle's axis from t0 to t1; seen
            // from the sketch's side that is clockwise when the axes are opposed.
            let (a, b) = (at(e.curve.point_at(t0)), at(e.curve.point_at(t1)));
            let (start, end) = if (facing > 0.0) == (t1 > t0) {
                (a, b)
            } else {
                (b, a)
            };
            Ok(ProjectedCurve::Arc { center, start, end })
        }
        _ => Err("Only straight and circular edges can be projected yet".into()),
    }
}

impl Regeneration {
    /// `data` with each projected edge moved to where it projects onto `frame` in this
    /// regeneration, or `None` when it has no projections. An edge that is gone or no
    /// longer projects stays where the sketch stores it, with a warning.
    pub fn update_projections(
        &self,
        data: &SketchData,
        frame: &Frame3,
        warnings: &mut Vec<String>,
    ) -> Option<SketchData> {
        if data.projections.is_empty() {
            return None;
        }
        let mut out = data.clone();
        for (i, p) in data.projections.iter().enumerate() {
            let moved = self
                .resolve_edge(&p.edge)
                .ok_or_else(|| "its edge no longer exists".to_string())
                .and_then(|(body, edge, _)| {
                    let solid = &self.body(body).ok_or("its body is gone")?.solid;
                    project_edge(solid, edge, frame).map_err(|e| e.to_lowercase())
                })
                .and_then(|at| out.move_projection(p.curve, &at));
            if let Err(e) = moved {
                warnings.push(format!(
                    "projected edge {} stays where it was stored: {e}",
                    i + 1
                ));
            }
        }
        Some(out)
    }
}

impl Regen<'_> {
    /// [`Regeneration::update_projections`] against the model built so far.
    pub(super) fn update_projections(
        &self,
        data: &SketchData,
        frame: &Frame3,
        warnings: &mut Vec<String>,
    ) -> Option<SketchData> {
        self.out.update_projections(data, frame, warnings)
    }
}
