//! Contact between components: whether two triangle meshes pass through each other.
//!
//! Touching does not count: two faces lying on each other, or an edge resting on a face,
//! are in contact but not interfering. Only triangles that cross each other's planes by
//! more than a tolerance and overlap along the line where the planes meet interfere.

use c360_core_math::{Aabb3, Point3, Rigid3, Vector3};

/// A body's triangles in its component's space, for contact tests.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContactMesh {
    triangles: Vec<[Point3; 3]>,
    bounds: Aabb3,
}

impl ContactMesh {
    /// A mesh from triangles.
    pub fn new(triangles: Vec<[Point3; 3]>) -> Self {
        let bounds = Aabb3::from_points(triangles.iter().flatten());
        Self { triangles, bounds }
    }

    /// Whether there are no triangles.
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// Add another mesh's triangles.
    pub fn extend(&mut self, other: &ContactMesh) {
        self.triangles.extend_from_slice(&other.triangles);
        self.bounds = self.bounds.union(&other.bounds);
    }
}

fn tri_bounds(t: &[Point3; 3]) -> Aabb3 {
    Aabb3::from_points(t.iter())
}

/// Where triangle `t` crosses the plane `(n, d)` (signed distances `ds`), projected on
/// `axis`: the interval, if it crosses by more than `eps` on both sides.
fn crossing(t: &[Point3; 3], ds: [f64; 3], axis: &Vector3, eps: f64) -> Option<(f64, f64)> {
    let max = ds.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let min = ds.iter().copied().fold(f64::INFINITY, f64::min);
    if max <= eps || min >= -eps {
        return None;
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut add = |p: Point3| {
        let s = p.coords.dot(axis);
        lo = lo.min(s);
        hi = hi.max(s);
    };
    for i in 0..3 {
        let j = (i + 1) % 3;
        let (a, b) = (ds[i], ds[j]);
        if a.abs() <= 1e-15 {
            add(t[i]);
        }
        if (a < 0.0 && b > 0.0) || (a > 0.0 && b < 0.0) {
            add(t[i] + (t[j] - t[i]) * (a / (a - b)));
        }
    }
    (lo <= hi).then_some((lo, hi))
}

fn plane(t: &[Point3; 3]) -> Option<(Vector3, f64)> {
    let n = (t[1] - t[0]).cross(&(t[2] - t[0])).try_normalize(1e-18)?;
    Some((n, n.dot(&t[0].coords)))
}

/// Whether triangles `a` and `b` pass through each other by more than `eps`.
pub fn triangles_interfere(a: &[Point3; 3], b: &[Point3; 3], eps: f64) -> bool {
    let (Some((na, da)), Some((nb, db))) = (plane(a), plane(b)) else {
        return false;
    };
    let line = na.cross(&nb);
    if line.norm() < 1e-9 {
        // Parallel or coplanar: lying on each other is contact, not interference.
        return false;
    }
    let axis = line.normalize();
    let dist = |t: &[Point3; 3], n: &Vector3, d: f64| t.map(|p| n.dot(&p.coords) - d);
    let Some((a0, a1)) = crossing(a, dist(a, &nb, db), &axis, eps) else {
        return false;
    };
    let Some((b0, b1)) = crossing(b, dist(b, &na, da), &axis, eps) else {
        return false;
    };
    a0.max(b0) < a1.min(b1) - eps
}

/// Whether mesh `a` placed at `wa` and mesh `b` placed at `wb` pass through each other
/// by more than `eps` (mm).
pub fn interfere(a: &ContactMesh, wa: &Rigid3, b: &ContactMesh, wb: &Rigid3, eps: f64) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    // Work in a's space.
    let to_a = wa.inverse() * wb;
    let b_tris: Vec<[Point3; 3]> = b.triangles.iter().map(|t| t.map(|p| to_a * p)).collect();
    let b_bounds = Aabb3::from_points(b_tris.iter().flatten());
    let overlap = a.bounds.expanded(eps).intersection(&b_bounds.expanded(eps));
    if overlap.is_empty() {
        return false;
    }
    let near_a: Vec<(&[Point3; 3], Aabb3)> = a
        .triangles
        .iter()
        .map(|t| (t, tri_bounds(t)))
        .filter(|(_, bb)| bb.intersects(&overlap))
        .collect();
    let near_b: Vec<(&[Point3; 3], Aabb3)> = b_tris
        .iter()
        .map(|t| (t, tri_bounds(t)))
        .filter(|(_, bb)| bb.intersects(&overlap))
        .collect();
    near_a.iter().any(|(ta, ba)| {
        near_b
            .iter()
            .any(|(tb, bb)| ba.intersects(bb) && triangles_interfere(ta, tb, eps))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 12 triangles of an axis-aligned box.
    fn cube(min: [f64; 3], size: f64) -> ContactMesh {
        let p = |x: usize, y: usize, z: usize| {
            Point3::new(
                min[0] + size * x as f64,
                min[1] + size * y as f64,
                min[2] + size * z as f64,
            )
        };
        let quads = [
            [p(0, 0, 0), p(1, 0, 0), p(1, 1, 0), p(0, 1, 0)],
            [p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)],
            [p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)],
            [p(0, 1, 0), p(1, 1, 0), p(1, 1, 1), p(0, 1, 1)],
            [p(0, 0, 0), p(0, 1, 0), p(0, 1, 1), p(0, 0, 1)],
            [p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)],
        ];
        ContactMesh::new(
            quads
                .iter()
                .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
                .collect(),
        )
    }

    #[test]
    fn overlapping_boxes_interfere_and_touching_ones_do_not() {
        let a = cube([0.0; 3], 10.0);
        let b = cube([0.0; 3], 10.0);
        let at = |x: f64, y: f64, z: f64| Rigid3::translation(x, y, z);
        let id = Rigid3::identity();
        assert!(interfere(&a, &id, &b, &at(5.0, 2.0, 3.0), 1e-6));
        // Face to face, edge to edge and far apart: no interference.
        assert!(!interfere(&a, &id, &b, &at(10.0, 0.0, 0.0), 1e-6));
        assert!(!interfere(&a, &id, &b, &at(10.0, 10.0, 0.0), 1e-6));
        assert!(!interfere(&a, &id, &b, &at(30.0, 0.0, 0.0), 1e-6));
        // Sliding along a shared face, offset sideways, still only touches.
        assert!(!interfere(&a, &id, &b, &at(10.0, 4.0, 3.0), 1e-6));
        // A sliver of overlap counts.
        assert!(interfere(&a, &id, &b, &at(9.9, 4.0, 3.0), 1e-6));
    }
}
