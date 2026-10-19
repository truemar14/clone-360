//! Mass properties by the divergence theorem over a closed, outward-oriented triangle mesh.
//!
//! Every triangle forms a signed tetrahedron with a reference point; summing their
//! volumes, first moments and second moments gives the solid's exactly for polyhedra and
//! to within the tessellation's chordal error for curved solids.

use c360_core_math::{Matrix3, Point3, Vector3};

use crate::tessellate::BodyMesh;

/// Volume, surface area, centroid and inertia of a solid with unit density.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassProperties {
    /// Enclosed volume (model units³). Equals the mass at unit density.
    pub volume: f64,
    /// Boundary surface area (model units²).
    pub area: f64,
    /// Centre of mass.
    pub centroid: Point3,
    /// Inertia tensor about the centroid, in world axes, at unit density.
    pub inertia: Matrix3,
}

impl MassProperties {
    /// Principal moments of inertia, ascending.
    pub fn principal_moments(&self) -> Vector3 {
        let mut m: Vec<f64> = self
            .inertia
            .symmetric_eigenvalues()
            .iter()
            .copied()
            .collect();
        m.sort_by(f64::total_cmp);
        Vector3::new(m[0], m[1], m[2])
    }
}

/// Mass properties of the region enclosed by a mesh with outward-facing triangles.
pub fn mass_properties_of_mesh(mesh: &BodyMesh) -> MassProperties {
    // Use the mean vertex as the reference point to keep the sums well conditioned far from
    // the origin.
    let mut reference = Vector3::zeros();
    let mut count = 0usize;
    for f in &mesh.faces {
        for p in &f.positions {
            reference += p.coords;
            count += 1;
        }
    }
    if count > 0 {
        reference /= count as f64;
    }
    let r = Point3::from(reference);

    let mut volume = 0.0;
    let mut area = 0.0;
    let mut first = Vector3::zeros();
    let mut second = Matrix3::zeros();
    for [p0, p1, p2] in mesh.triangles() {
        let (a, b, c) = (p0 - r, p1 - r, p2 - r);
        area += 0.5 * (b - a).cross(&(c - a)).norm();
        let det = a.dot(&b.cross(&c));
        volume += det / 6.0;
        let s = a + b + c;
        first += s * (det / 24.0);
        second += (a * a.transpose() + b * b.transpose() + c * c.transpose() + s * s.transpose())
            * (det / 120.0);
    }
    let rel = if volume.abs() > 0.0 {
        first / volume
    } else {
        Vector3::zeros()
    };
    // Covariance about the centroid, then I = tr(C)·1 − C.
    let cov = second - rel * rel.transpose() * volume;
    let inertia = Matrix3::identity() * cov.trace() - cov;
    MassProperties {
        volume,
        area,
        centroid: r + rel,
        inertia,
    }
}
