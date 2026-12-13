//! Deterministic sampling of edges and loops into polylines.
//!
//! Each edge is discretised once, from its own curve and tolerance, so every face that
//! uses the edge sees exactly the same points (bit for bit). Tessellation relies on this
//! for watertight meshes; validation uses it to measure loop winding.

use c360_core_math::{Point2, Point3};

use crate::TopologyError;
use crate::geom::{FaceSurface, SamplingTolerance};
use crate::solid::{CoedgeId, EdgeId, LoopId, Solid};

/// One point of a sampled face boundary: its position in the face's parameter space and
/// in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundaryPoint {
    /// Parameter-space position on the face's surface.
    pub uv: Point2,
    /// Model-space position (taken from the edge, not re-evaluated on the surface).
    pub point: Point3,
}

impl Solid {
    /// Curve parameters sampling edge `e` from start to end within `opts`.
    pub fn edge_params(&self, e: EdgeId, opts: &SamplingTolerance) -> Vec<f64> {
        let edge = self.edge(e);
        edge.curve.sample_params(edge.t_start, edge.t_end, opts)
    }

    /// The edge as a polyline from its start vertex to its end vertex. The end points are
    /// the vertices' exact positions.
    pub fn edge_polyline(&self, e: EdgeId, opts: &SamplingTolerance) -> Vec<Point3> {
        self.edge_points(e, &self.edge_params(e, opts))
    }

    /// Points of edge `e` at parameters `ts` (as returned by [`Self::edge_params`]), with
    /// the first and last replaced by the exact vertex positions.
    fn edge_points(&self, e: EdgeId, ts: &[f64]) -> Vec<Point3> {
        let edge = self.edge(e);
        let last = ts.len() - 1;
        ts.iter()
            .enumerate()
            .map(|(i, &t)| match i {
                0 => self.vertex(edge.start).point,
                i if i == last => self.vertex(edge.end).point,
                _ => edge.curve.point_at(t),
            })
            .collect()
    }

    /// The loop as a closed polyline on `surface` (the first point is not repeated at the
    /// end). Parameter-space positions come from the coedges' p-curves, or by projection
    /// on planes and NURBS surfaces. A vertex loop yields an empty boundary.
    pub fn loop_boundary(
        &self,
        l: LoopId,
        surface: &FaceSurface,
        opts: &SamplingTolerance,
    ) -> Result<Vec<BoundaryPoint>, TopologyError> {
        let mut out = Vec::new();
        let coedges = self.loop_coedges(l);
        let uv_of =
            |c: CoedgeId, t: f64, p: &Point3| match (&self.coedge(c).pcurve, surface.is_planar()) {
                (Some(pc), _) => Ok(pc.uv_at(t)),
                // Planes, and NURBS surfaces away from a seam, have one parameter pair per
                // point, so projection is unambiguous.
                (None, true) => Ok(surface.param_of(p)),
                (None, false) if !surface.is_analytic() && !self.is_seam(c) => {
                    Ok(surface.param_of(p))
                }
                (None, false) => Err(TopologyError::MissingPCurve(c)),
            };
        for (k, &c) in coedges.iter().enumerate() {
            let co = self.coedge(c);
            let mut ts = self.edge_params(co.edge, opts);
            let mut pts = self.edge_points(co.edge, &ts);
            if !co.forward {
                ts.reverse();
                pts.reverse();
            }
            let (t_end, p_end) = (ts.pop().unwrap_or_default(), pts.pop());
            for (t, p) in ts.into_iter().zip(pts) {
                out.push(BoundaryPoint {
                    uv: uv_of(c, t, &p)?,
                    point: p,
                });
            }
            // Where the next coedge starts elsewhere in parameter space (along a pole or
            // an apex, which is one point in model space), keep this one's end too, so the
            // polygon follows the singular line.
            if let (Some(p_end), Some(pc)) = (p_end, &co.pcurve) {
                let next = coedges[(k + 1) % coedges.len()];
                let nco = self.coedge(next);
                let nedge = self.edge(nco.edge);
                let t_next = if nco.forward {
                    nedge.t_start
                } else {
                    nedge.t_end
                };
                let end_uv = pc.uv_at(t_end);
                let next_uv = uv_of(next, t_next, &p_end)?;
                if (end_uv - next_uv).norm() > 1e-9 * (1.0 + end_uv.coords.norm()) {
                    out.push(BoundaryPoint {
                        uv: end_uv,
                        point: p_end,
                    });
                }
            }
        }
        Ok(out)
    }
}

/// Twice the signed area of a closed polygon (positive if counter-clockwise).
pub fn signed_area2(poly: &[Point2]) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum()
}
