//! A neutral indexed triangle mesh, the exchange type for STL, OBJ and 3MF.
//!
//! Positions are `f64` millimetres like the rest of the modeling stack. The layout
//! (shared positions, optional per-vertex normals, `u32` index triples) is what B-rep
//! tessellation produces, so a tessellated body can be exported without conversion.

use std::collections::HashMap;

use c360_core_math::{Point3, Vector3};

/// An indexed triangle mesh.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    /// Object name, empty if the source had none.
    pub name: String,
    /// Vertex positions (mm).
    pub positions: Vec<Point3>,
    /// Per-vertex unit normals: either empty or the same length as `positions`.
    pub normals: Vec<Vector3>,
    /// Triangles as counter-clockwise (seen from outside) index triples into `positions`.
    pub triangles: Vec<[u32; 3]>,
}

/// What [`Mesh::cleanup`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanupReport {
    /// Vertices merged into another vertex within the weld tolerance.
    pub merged_vertices: usize,
    /// Triangles removed because they had repeated vertices or (near-)zero area.
    pub removed_degenerate: usize,
    /// Vertices removed because no triangle referenced them.
    pub removed_unused: usize,
    /// Remaining triangles with three distinct vertices but zero area (collinear corners).
    pub zero_area: usize,
}

impl Mesh {
    /// An empty mesh with a name.
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Whether the mesh has no triangles.
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// The three corner positions of triangle `index`.
    pub fn triangle_points(&self, index: usize) -> [Point3; 3] {
        self.triangles[index].map(|v| self.positions[v as usize])
    }

    /// The unit normal of triangle `index` from its winding, or zero if it is degenerate.
    pub fn face_normal(&self, index: usize) -> Vector3 {
        let [a, b, c] = self.triangle_points(index);
        triangle_normal(&a, &b, &c)
    }

    /// Axis-aligned bounds `(min, max)`, or `None` for a mesh without vertices.
    pub fn bounds(&self) -> Option<(Point3, Point3)> {
        let first = *self.positions.first()?;
        Some(
            self.positions
                .iter()
                .fold((first, first), |(lo, hi), p| (lo.inf(p), hi.sup(p))),
        )
    }

    /// Multiply all positions by `factor` (unit conversion).
    pub fn scale(&mut self, factor: f64) {
        if factor != 1.0 {
            for p in &mut self.positions {
                p.coords *= factor;
            }
        }
    }

    /// Check that every index is in range and normals match positions.
    pub fn validate(&self) -> Result<(), String> {
        if !self.normals.is_empty() && self.normals.len() != self.positions.len() {
            return Err(format!(
                "{} normals for {} vertices",
                self.normals.len(),
                self.positions.len()
            ));
        }
        let n = self.positions.len();
        if let Some(t) = self
            .triangles
            .iter()
            .find(|t| t.iter().any(|&i| i as usize >= n))
        {
            return Err(format!(
                "triangle {t:?} references a vertex out of range ({n} vertices)"
            ));
        }
        Ok(())
    }

    /// Recompute area-weighted per-vertex normals from the triangles.
    pub fn compute_vertex_normals(&mut self) {
        let mut normals = vec![Vector3::zeros(); self.positions.len()];
        for t in &self.triangles {
            let [a, b, c] = t.map(|v| self.positions[v as usize]);
            // Unnormalized cross product: weights by twice the triangle area.
            let n = (b - a).cross(&(c - a));
            for &v in t {
                normals[v as usize] += n;
            }
        }
        for n in &mut normals {
            let len = n.norm();
            if len > 0.0 {
                *n /= len;
            }
        }
        self.normals = normals;
    }

    /// Weld vertices closer than `weld_tolerance`, drop triangles that become degenerate
    /// (two corners on the same vertex), and drop vertices no triangle uses. Vertices with
    /// different per-vertex normals are never merged, so flat-shaded and smooth-shaded
    /// meshes keep their shading.
    ///
    /// Zero-area triangles with three distinct vertices are counted in
    /// [`CleanupReport::zero_area`] but kept: removing one would leave its neighbours with
    /// T-junctions and open a closed mesh.
    pub fn cleanup(&mut self, weld_tolerance: f64) -> CleanupReport {
        let mut report = CleanupReport::default();

        let remap = if weld_tolerance > 0.0 {
            weld_map(&self.positions, &self.normals, weld_tolerance)
        } else {
            exact_weld_map(&self.positions, &self.normals)
        };
        report.merged_vertices = remap
            .iter()
            .enumerate()
            .filter(|&(i, &r)| i != r as usize)
            .count();

        let before = self.triangles.len();
        let positions = &self.positions;
        let mut zero_area = 0;
        self.triangles.retain_mut(|t| {
            *t = t.map(|v| remap[v as usize]);
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                return false;
            }
            let [a, b, c] = t.map(|v| positions[v as usize]);
            if (b - a).cross(&(c - a)).norm_squared() == 0.0 {
                zero_area += 1;
            }
            true
        });
        report.zero_area = zero_area;
        report.removed_degenerate = before - self.triangles.len();

        // Compact: keep only referenced vertices, in first-use order of the original array.
        let mut used = vec![false; self.positions.len()];
        for t in &self.triangles {
            for &v in t {
                used[v as usize] = true;
            }
        }
        let mut new_index = vec![u32::MAX; self.positions.len()];
        let mut next = 0u32;
        for (i, u) in used.iter().enumerate() {
            if *u {
                new_index[i] = next;
                next += 1;
            }
        }
        let kept = next as usize;
        report.removed_unused = self.positions.len() - kept - report.merged_vertices;
        self.positions = keep_used(&self.positions, &used);
        if !self.normals.is_empty() {
            self.normals = keep_used(&self.normals, &used);
        }
        for t in &mut self.triangles {
            *t = t.map(|v| new_index[v as usize]);
        }
        report
    }
}

fn keep_used<T: Copy>(items: &[T], used: &[bool]) -> Vec<T> {
    items
        .iter()
        .zip(used)
        .filter(|(_, u)| **u)
        .map(|(x, _)| *x)
        .collect()
}

/// Unit normal of a triangle from its winding, or zero if it is degenerate.
pub fn triangle_normal(a: &Point3, b: &Point3, c: &Point3) -> Vector3 {
    let n = (b - a).cross(&(c - a));
    let len = n.norm();
    if len > 0.0 && len.is_finite() {
        n / len
    } else {
        Vector3::zeros()
    }
}

/// Maps each vertex to the first earlier vertex with bit-identical coordinates (and normal,
/// when `normals` is not empty).
fn exact_weld_map(positions: &[Point3], normals: &[Vector3]) -> Vec<u32> {
    let mut seen: HashMap<([u64; 3], [u64; 3]), u32> = HashMap::with_capacity(positions.len());
    positions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let n = normals.get(i).map_or([0; 3], vector_key);
            *seen.entry((point_key(p), n)).or_insert(i as u32)
        })
        .collect()
}

/// Maps each vertex to the first earlier vertex within `tol`, using a uniform grid of cell
/// size `tol` so each lookup checks the 27 neighbouring cells. Vertices whose normals differ
/// by more than 1e-9 are kept apart.
fn weld_map(positions: &[Point3], normals: &[Vector3], tol: f64) -> Vec<u32> {
    let cell = |p: &Point3| -> [i64; 3] { [p.x, p.y, p.z].map(|c| (c / tol).floor() as i64) };
    let tol2 = tol * tol;
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::with_capacity(positions.len());
    let mut remap = Vec::with_capacity(positions.len());
    for (i, p) in positions.iter().enumerate() {
        let c = cell(p);
        let mut found = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = grid.get(&[
                        c[0].saturating_add(dx),
                        c[1].saturating_add(dy),
                        c[2].saturating_add(dz),
                    ]) && let Some(&j) = bucket.iter().find(|&&j| {
                        (positions[j as usize] - p).norm_squared() <= tol2
                            && normals
                                .get(i)
                                .is_none_or(|n| (normals[j as usize] - n).norm_squared() <= 1e-18)
                    }) {
                        found = Some(j);
                        break 'search;
                    }
                }
            }
        }
        match found {
            Some(j) => remap.push(j),
            None => {
                grid.entry(c).or_default().push(i as u32);
                remap.push(i as u32);
            }
        }
    }
    remap
}

/// Hash key for exact (bitwise) vertex identity; `-0.0` and `0.0` are treated as equal.
fn point_key(p: &Point3) -> [u64; 3] {
    vector_key(&p.coords)
}

fn vector_key(v: &Vector3) -> [u64; 3] {
    [v.x, v.y, v.z].map(|c| if c == 0.0 { 0 } else { c.to_bits() })
}

/// Builds an indexed [`Mesh`] from a stream of triangle soup, as STL delivers it.
///
/// Vertices with bit-identical coordinates are shared. Vertex order is authoritative for
/// orientation, as in the STL specification and in slicers; stored facet normals that
/// point against the winding are only counted (see
/// [`disagreeing_normals`](Self::disagreeing_normals)), because exporters that transform a
/// mesh often leave its normals stale.
#[derive(Debug, Default)]
pub struct MeshBuilder {
    mesh: Mesh,
    index: HashMap<[u64; 3], u32>,
    disagreeing: usize,
}

impl MeshBuilder {
    /// Start an empty mesh with a name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            mesh: Mesh::named(name),
            ..Self::default()
        }
    }

    /// Return the index of a vertex at `p`, adding it if new.
    pub fn vertex(&mut self, p: Point3) -> u32 {
        let mesh = &mut self.mesh;
        *self.index.entry(point_key(&p)).or_insert_with(|| {
            mesh.positions.push(p);
            (mesh.positions.len() - 1) as u32
        })
    }

    /// Add a triangle, sharing vertices with earlier ones. `normal` is the stored facet
    /// normal, if the format has one.
    pub fn push_triangle(&mut self, corners: [Point3; 3], normal: Option<Vector3>) {
        let t = corners.map(|p| self.vertex(p));
        if let Some(n) = normal {
            let winding = (corners[1] - corners[0]).cross(&(corners[2] - corners[0]));
            if n.dot(&winding) < 0.0 {
                self.disagreeing += 1;
            }
        }
        self.mesh.triangles.push(t);
    }

    /// How many triangles had a stored normal pointing against their winding.
    pub fn disagreeing_normals(&self) -> usize {
        self.disagreeing
    }

    /// Finish and return the mesh.
    pub fn finish(self) -> Mesh {
        self.mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    #[test]
    fn builder_shares_vertices_and_trusts_winding() {
        let mut b = MeshBuilder::new("quad");
        b.push_triangle([p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.)], None);
        // Clockwise as given, but the stored normal says +Z: counted, not flipped.
        b.push_triangle(
            [p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.)],
            Some(Vector3::z()),
        );
        assert_eq!(b.disagreeing_normals(), 1);
        let m = b.finish();
        assert_eq!(m.positions.len(), 4);
        assert_eq!(m.triangles.len(), 2);
        assert!((m.face_normal(1) + Vector3::z()).norm() < 1e-12);
        m.validate().unwrap();
    }

    #[test]
    fn cleanup_welds_and_drops_degenerates() {
        let mut m = Mesh {
            positions: vec![
                p(0., 0., 0.),
                p(1., 0., 0.),
                p(0., 1., 0.),
                p(1e-9, 0., 0.), // weld target of vertex 0
                p(0.5, 0., 0.),  // makes a zero-area sliver with 0 and 1
                p(9., 9., 9.),   // unused
            ],
            normals: vec![],
            triangles: vec![[3, 1, 2], [0, 4, 1], [0, 0, 2]],
            name: String::new(),
        };
        let r = m.cleanup(1e-6);
        assert_eq!(r.merged_vertices, 1);
        // Only the triangle with a repeated vertex goes; the sliver is kept and counted.
        assert_eq!(r.removed_degenerate, 1);
        assert_eq!(r.zero_area, 1);
        assert_eq!(r.removed_unused, 1);
        assert_eq!(m.triangles, vec![[0, 1, 2], [0, 3, 1]]);
        assert_eq!(m.positions.len(), 4);
        m.validate().unwrap();
    }

    #[test]
    fn weld_grid_does_not_overflow() {
        let mut m = Mesh {
            positions: vec![p(1e300, 0., 0.), p(-1e300, 1., 0.), p(0., 1e300, 0.)],
            triangles: vec![[0, 1, 2]],
            ..Mesh::default()
        };
        assert_eq!(m.cleanup(1e-12).merged_vertices, 0);
    }

    #[test]
    fn cleanup_without_tolerance_only_merges_exact() {
        let mut m = Mesh {
            positions: vec![p(0., 0., 0.), p(1., 0., 0.), p(0., 1., 0.), p(-0., 0., 0.)],
            triangles: vec![[3, 1, 2]],
            ..Mesh::default()
        };
        let r = m.cleanup(0.0);
        assert_eq!(r.merged_vertices, 1);
        assert_eq!(m.positions.len(), 3);
    }

    #[test]
    fn cleanup_keeps_vertices_with_different_normals() {
        let mut m = Mesh {
            positions: vec![p(0., 0., 0.), p(1., 0., 0.), p(0., 1., 0.), p(0., 0., 0.)],
            normals: vec![Vector3::z(), Vector3::z(), Vector3::z(), Vector3::x()],
            triangles: vec![[0, 1, 2], [3, 1, 2]],
            ..Mesh::default()
        };
        for tol in [0.0, 1e-3] {
            let mut m = m.clone();
            assert_eq!(m.cleanup(tol).merged_vertices, 0);
            assert_eq!(m.positions.len(), 4);
        }
        m.normals[3] = Vector3::z();
        assert_eq!(m.cleanup(1e-3).merged_vertices, 1);
    }

    #[test]
    fn vertex_normals_and_bounds() {
        let mut m = Mesh {
            positions: vec![p(0., 0., 0.), p(2., 0., 0.), p(0., 3., 1.)],
            triangles: vec![[0, 1, 2]],
            ..Mesh::default()
        };
        m.compute_vertex_normals();
        assert!((m.normals[0] - m.face_normal(0)).norm() < 1e-12);
        assert_eq!(m.bounds(), Some((p(0., 0., 0.), p(2., 3., 1.))));
        m.scale(2.0);
        assert_eq!(m.positions[1], p(4., 0., 0.));
        assert!(m.validate().is_ok());
        m.triangles.push([0, 1, 7]);
        assert!(m.validate().is_err());
    }
}
