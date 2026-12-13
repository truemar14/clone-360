//! Faces prepared for a curved boolean: their surface, boundary, parameter-space outline
//! and the queries the boolean asks of them.

use std::f64::consts::TAU;

use c360_core_math::{Aabb3, Interval, Point2, Point3, Vector3};
use c360_topology::geom::{FaceSurface, SamplingTolerance};
use c360_topology::{EdgeId, FaceId, Solid};

use crate::{InputRef, KernelError};

/// Parameter periods of a surface: `u` is an angle on every surface of revolution, `v`
/// also on a torus; planes and NURBS surfaces have none.
pub(crate) fn periods(s: &FaceSurface) -> (Option<f64>, Option<f64>) {
    match s {
        FaceSurface::Plane(_) | FaceSurface::Nurbs(_) => (None, None),
        FaceSurface::Torus(_) => (Some(TAU), Some(TAU)),
        FaceSurface::Cylinder(_) | FaceSurface::Cone(_) | FaceSurface::Sphere(_) => {
            (Some(TAU), None)
        }
    }
}

/// `uv` moved by whole periods to be nearest `reference`.
pub(crate) fn near_copy(uv: Point2, reference: Point2, s: &FaceSurface) -> Point2 {
    let (pu, pv) = periods(s);
    let shift = |x: f64, r: f64, p: Option<f64>| match p {
        Some(p) => x + ((r - x) / p).round() * p,
        None => x,
    };
    Point2::new(shift(uv.x, reference.x, pu), shift(uv.y, reference.y, pv))
}

/// Whether `p` is at a parameterisation singularity of `s`, where `u` is arbitrary (a
/// sphere's pole, a cone's apex).
pub(crate) fn is_singular(s: &FaceSurface, p: &Point3, tol: f64) -> bool {
    match s {
        FaceSurface::Sphere(_) => {
            let l = s.frame().to_local(p);
            l.x.hypot(l.y) <= tol
        }
        FaceSurface::Cone(c) => {
            let l = s.frame().to_local(p);
            let (sa, _) = c.half_angle.sin_cos();
            sa.abs() > 1e-12 && l.x.hypot(l.y) <= tol && {
                let uv = s.param_of(p);
                (c.radius + uv.y * sa).abs() <= tol
            }
        }
        _ => false,
    }
}

/// The outward unit normal of a face on `s` at `p` (with `same_sense`), defined at a
/// cone's apex too (the axis direction on the cone's closed side).
pub(crate) fn outward_normal(s: &FaceSurface, same_sense: bool, p: &Point3, tol: f64) -> Vector3 {
    let n = match s {
        FaceSurface::Cone(c) if is_singular(s, p, tol) => {
            let sa = c.half_angle.sin();
            -c.frame.z.into_inner() * sa.signum()
        }
        _ => s.normal_near(p),
    };
    if same_sense { n } else { -n }
}

/// A face of a boolean operand.
#[derive(Debug, Clone)]
pub(crate) struct FaceData {
    pub surface: FaceSurface,
    pub same_sense: bool,
    /// Coedges of each loop (outer first): edge and direction.
    pub loops: Vec<Vec<(EdgeId, bool)>>,
    /// The loops as parameter-space polygons (finely sampled).
    pub polys: Vec<Vec<Point2>>,
    /// Centre of the outline in parameter space: the reference for choosing among
    /// periodic copies.
    pub center: Point2,
    /// Model-space box of the face.
    pub bbox: Aabb3,
    /// The original input faces this face came from.
    pub orig: Vec<InputRef>,
    /// `v` values of singular lines (poles, apex) the outline touches.
    pub singular_v: Vec<f64>,
}

impl FaceData {
    pub fn new(
        solid: &Solid,
        id: FaceId,
        orig: Vec<InputRef>,
        tol: f64,
    ) -> Result<Self, KernelError> {
        let face = solid.face(id);
        let surface = solid.face_surface(id).ok_or_else(|| {
            KernelError::InvalidInput(format!("{id:?} has no surface and no outer loop"))
        })?;
        if face.loops.iter().any(|&l| solid.loop_(l).first.is_none()) {
            return Err(KernelError::Unsupported(
                "booleans of faces bounded by vertex loops",
            ));
        }
        let fine = SamplingTolerance::new(f64::INFINITY, 0.05);
        let mut loops: Vec<Vec<(EdgeId, bool)>> = Vec::new();
        let mut polys = Vec::new();
        let mut bbox = Aabb3::EMPTY;
        let mut singular_v = Vec::new();
        for &l in &face.loops {
            loops.push(
                solid
                    .loop_coedges(l)
                    .into_iter()
                    .map(|c| {
                        let co = solid.coedge(c);
                        (co.edge, co.forward)
                    })
                    .collect(),
            );
            let b = solid
                .loop_boundary(l, &surface, &fine)
                .map_err(|e| KernelError::InvalidInput(e.to_string()))?;
            for p in &b {
                bbox.include(&p.point);
                if is_singular(&surface, &p.point, tol) {
                    singular_v.push(p.uv.y);
                }
            }
            polys.push(b.iter().map(|p| p.uv).collect::<Vec<_>>());
        }
        for (e, _) in loops.iter().flatten() {
            let edge = solid.edge(*e);
            bbox = bbox.union(&edge.curve.bounding_box(edge.t_start, edge.t_end));
        }
        // Curved faces bulge between their edges; include the surface's box over the
        // outline's parameter range.
        let mut lo = Point2::new(f64::INFINITY, f64::INFINITY);
        let mut hi = Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for q in polys.iter().flatten() {
            lo = lo.inf(q);
            hi = hi.sup(q);
        }
        if !surface.is_planar() && lo.x.is_finite() {
            let d = c360_geometry::SurfaceDomain::new(
                Interval::new(lo.x, hi.x),
                Interval::new(lo.y, hi.y),
            );
            bbox = bbox.union(&c360_geometry::Surface::bounding_box(&surface, d));
        }
        let center = if lo.x.is_finite() {
            Point2::from((lo.coords + hi.coords) / 2.0)
        } else {
            Point2::origin()
        };
        Ok(Self {
            surface,
            same_sense: face.same_sense,
            loops,
            polys,
            center,
            bbox: bbox.expanded(tol),
            orig,
            singular_v,
        })
    }

    /// The parameters of `p` (on the surface) nearest the outline's centre.
    pub fn uv(&self, p: &Point3) -> Point2 {
        near_copy(self.surface.param_of(p), self.center, &self.surface)
    }

    /// Whether `p`, a point on the face's surface, lies in the face or on its boundary
    /// (within `tol`).
    pub fn contains(&self, solid: &Solid, p: &Point3, tol: f64) -> bool {
        if !self.bbox.expanded(tol).contains(p) {
            return false;
        }
        if self.on_boundary(solid, p, tol) {
            return true;
        }
        if is_singular(&self.surface, p, tol) {
            let v = self.surface.param_of(p).y;
            return self.singular_v.iter().any(|w| (w - v).abs() <= 1e-6);
        }
        let uv = self.uv(p);
        point_in_polys(&uv, &self.polys)
    }

    /// Whether `p` lies within `tol` of one of the face's boundary edges.
    pub fn on_boundary(&self, solid: &Solid, p: &Point3, tol: f64) -> bool {
        self.loops.iter().flatten().any(|(e, _)| {
            let edge = solid.edge(*e);
            let b = edge
                .curve
                .bounding_box(edge.t_start, edge.t_end)
                .expanded(tol);
            b.contains(p)
                && edge
                    .curve
                    .curve()
                    .closest_point(p, Interval::new(edge.t_start, edge.t_end))
                    .distance
                    <= tol
        })
    }
}

/// Even–odd point-in-polygon over several loops.
pub(crate) fn point_in_polys(p: &Point2, loops: &[Vec<Point2>]) -> bool {
    super::super::point_in_loops(p, loops)
}

/// Twice the signed area of a parameter-space polygon.
pub(crate) fn area2(poly: &[Point2]) -> f64 {
    super::super::area2(poly)
}
