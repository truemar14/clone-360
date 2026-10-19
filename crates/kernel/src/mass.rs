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
    let r = mean_vertex(mesh);
    MeshIntegrals::of(mesh, r).properties(r)
}

/// The mean of a mesh's vertex positions (the origin for an empty mesh).
pub(crate) fn mean_vertex(mesh: &BodyMesh) -> Point3 {
    let mut sum = Vector3::zeros();
    let mut count = 0usize;
    for f in &mesh.faces {
        for p in &f.positions {
            sum += p.coords;
            count += 1;
        }
    }
    Point3::from(if count > 0 { sum / count as f64 } else { sum })
}

/// The raw integrals behind [`MassProperties`], taken about a reference point. They are
/// linear in the mesh, so integrals of different meshes can be combined (Richardson
/// extrapolation) before deriving the centroid and inertia.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeshIntegrals {
    pub volume: f64,
    pub area: f64,
    /// `∫ x dV`, relative to the reference point.
    pub first: Vector3,
    /// `∫ x xᵀ dV`, relative to the reference point.
    pub second: Matrix3,
}

impl MeshIntegrals {
    /// Integrals over the region enclosed by `mesh`, about `r`.
    pub fn of(mesh: &BodyMesh, r: Point3) -> Self {
        let mut out = Self {
            volume: 0.0,
            area: 0.0,
            first: Vector3::zeros(),
            second: Matrix3::zeros(),
        };
        for [p0, p1, p2] in mesh.triangles() {
            let (a, b, c) = (p0 - r, p1 - r, p2 - r);
            out.area += 0.5 * (b - a).cross(&(c - a)).norm();
            let det = a.dot(&b.cross(&c));
            out.volume += det / 6.0;
            let s = a + b + c;
            out.first += s * (det / 24.0);
            out.second +=
                (a * a.transpose() + b * b.transpose() + c * c.transpose() + s * s.transpose())
                    * (det / 120.0);
        }
        out
    }

    /// `w0·self + w1·other`, term by term.
    pub fn combine(&self, w0: f64, other: &Self, w1: f64) -> Self {
        Self {
            volume: w0 * self.volume + w1 * other.volume,
            area: w0 * self.area + w1 * other.area,
            first: self.first * w0 + other.first * w1,
            second: self.second * w0 + other.second * w1,
        }
    }

    /// Mass properties from integrals taken about `r`.
    pub fn properties(&self, r: Point3) -> MassProperties {
        let rel = if self.volume.abs() > 0.0 {
            self.first / self.volume
        } else {
            Vector3::zeros()
        };
        // Covariance about the centroid, then I = tr(C)·1 − C.
        let cov = self.second - rel * rel.transpose() * self.volume;
        let inertia = Matrix3::identity() * cov.trace() - cov;
        MassProperties {
            volume: self.volume,
            area: self.area,
            centroid: r + rel,
            inertia,
        }
    }
}
