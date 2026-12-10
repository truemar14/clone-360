//! The renderer's input format: a tessellated body as produced by the kernel.
//!
//! [`MeshData`] is deliberately plain: `f64` positions in model space (millimetres), one
//! face id per triangle and the B-rep edges as polylines. The kernel's tessellator fills
//! it; the renderer never sees B-rep types. Conversion to `f32` happens when a mesh is
//! added to a [`Scene`](crate::Scene), relative to the mesh's own bounding-box centre so
//! that bodies far from the origin keep full precision on the GPU.

use c360_core_math::{Point3, Vector3};

/// A tessellated body ready to be added to a [`Scene`](crate::Scene).
///
/// Ids (`face_ids`, [`EdgePolyline::id`], [`VertexMarker::id`]) are opaque to the renderer;
/// they are handed back unchanged by picking so the caller can map them to its own B-rep
/// entities.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    /// Vertex positions in model space.
    pub positions: Vec<Point3>,
    /// Per-vertex normals, same length as `positions`. They need not be unit length.
    pub normals: Vec<Vector3>,
    /// Triangle list: three indices into `positions` per triangle, counter-clockwise when
    /// seen from outside the body.
    pub indices: Vec<u32>,
    /// The B-rep face each triangle belongs to, one entry per triangle.
    pub face_ids: Vec<u32>,
    /// B-rep edges as polylines (feature edges drawn as dark lines and pickable).
    pub edges: Vec<EdgePolyline>,
    /// B-rep vertices (pickable points).
    pub vertices: Vec<VertexMarker>,
}

/// One B-rep edge, tessellated into a polyline.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgePolyline {
    /// Caller-defined edge id, returned by picking.
    pub id: u32,
    /// At least two points. Closed edges repeat the first point at the end.
    pub points: Vec<Point3>,
}

/// One B-rep vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertexMarker {
    /// Caller-defined vertex id, returned by picking.
    pub id: u32,
    /// Position in model space.
    pub position: Point3,
}

/// Why a [`MeshData`] was rejected.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum MeshError {
    /// `normals.len() != positions.len()`.
    #[error("{normals} normals for {positions} positions")]
    NormalCount {
        /// Number of positions.
        positions: usize,
        /// Number of normals.
        normals: usize,
    },
    /// `indices.len()` is not a multiple of three.
    #[error("index count {0} is not a multiple of 3")]
    NotTriangles(usize),
    /// An index points past the end of `positions`.
    #[error("index {index} out of range for {len} vertices")]
    IndexOutOfRange {
        /// The offending index.
        index: u32,
        /// Number of vertices.
        len: usize,
    },
    /// `face_ids.len()` differs from the triangle count.
    #[error("{face_ids} face ids for {triangles} triangles")]
    FaceIdCount {
        /// Number of triangles.
        triangles: usize,
        /// Number of face ids.
        face_ids: usize,
    },
    /// An edge polyline has fewer than two points.
    #[error("edge {0} has fewer than two points")]
    DegenerateEdge(u32),
    /// A coordinate is NaN or infinite.
    #[error("mesh contains a non-finite coordinate")]
    NonFinite,
}

impl MeshData {
    /// Convert a kernel tessellation. Face and edge ids are the B-rep arena indices, so
    /// picks map straight back to the body's faces and edges; vertex markers sit at the
    /// ends of every open edge.
    pub fn from_body_mesh(mesh: &c360_kernel::BodyMesh) -> Self {
        let mut out = Self::default();
        for face in &mesh.faces {
            let base = out.positions.len() as u32;
            out.positions.extend_from_slice(&face.positions);
            out.normals.extend_from_slice(&face.normals);
            for t in &face.triangles {
                out.indices.extend(t.iter().map(|i| base + i));
                out.face_ids.push(face.face.index());
            }
        }
        let mut seen: Vec<Point3> = Vec::new();
        for edge in &mesh.edges {
            if edge.points.len() < 2 {
                continue;
            }
            out.edges.push(EdgePolyline {
                id: edge.edge.index(),
                points: edge.points.clone(),
            });
            let (first, last) = (edge.points[0], edge.points[edge.points.len() - 1]);
            for p in [first, last] {
                if (first - last).norm() > 1e-9 && !seen.iter().any(|q| (q - p).norm() < 1e-9) {
                    out.vertices.push(VertexMarker {
                        id: seen.len() as u32,
                        position: p,
                    });
                    seen.push(p);
                }
            }
        }
        out
    }

    /// Number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Check the structural invariants the renderer relies on.
    pub fn validate(&self) -> Result<(), MeshError> {
        if self.normals.len() != self.positions.len() {
            return Err(MeshError::NormalCount {
                positions: self.positions.len(),
                normals: self.normals.len(),
            });
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(MeshError::NotTriangles(self.indices.len()));
        }
        if let Some(&index) = self
            .indices
            .iter()
            .find(|&&i| i as usize >= self.positions.len())
        {
            return Err(MeshError::IndexOutOfRange {
                index,
                len: self.positions.len(),
            });
        }
        if self.face_ids.len() != self.triangle_count() {
            return Err(MeshError::FaceIdCount {
                triangles: self.triangle_count(),
                face_ids: self.face_ids.len(),
            });
        }
        if let Some(edge) = self.edges.iter().find(|e| e.points.len() < 2) {
            return Err(MeshError::DegenerateEdge(edge.id));
        }
        let finite = |p: &Point3| p.iter().all(|c| c.is_finite());
        let all_finite = self.positions.iter().all(finite)
            && self.normals.iter().all(|n| n.iter().all(|c| c.is_finite()))
            && self.edges.iter().flat_map(|e| &e.points).all(finite)
            && self.vertices.iter().all(|v| finite(&v.position));
        if !all_finite {
            return Err(MeshError::NonFinite);
        }
        Ok(())
    }

    /// Axis-aligned bounds of everything in the mesh (triangles, edges and vertices), or
    /// `None` if it is empty.
    pub fn bounds(&self) -> Option<(Point3, Point3)> {
        let points = self
            .positions
            .iter()
            .chain(self.edges.iter().flat_map(|e| &e.points))
            .chain(self.vertices.iter().map(|v| &v.position));
        points.fold(None, |acc, p| match acc {
            None => Some((*p, *p)),
            Some((lo, hi)) => Some((lo.inf(p), hi.sup(p))),
        })
    }

    /// An axis-aligned box from `min` to `max`, tessellated like a B-rep solid: six planar
    /// faces (ids 0..6 in the order -X, +X, -Y, +Y, -Z, +Z), twelve edges and eight vertices.
    /// Useful for tests and as a placeholder until the kernel feeds real bodies.
    pub fn cuboid(min: Point3, max: Point3) -> Self {
        let corner = |i: usize| {
            Point3::new(
                if i & 1 == 0 { min.x } else { max.x },
                if i & 2 == 0 { min.y } else { max.y },
                if i & 4 == 0 { min.z } else { max.z },
            )
        };
        // Corner indices per face, counter-clockwise seen from outside.
        const FACES: [([usize; 4], [f64; 3]); 6] = [
            ([0, 4, 6, 2], [-1.0, 0.0, 0.0]),
            ([1, 3, 7, 5], [1.0, 0.0, 0.0]),
            ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
            ([2, 6, 7, 3], [0.0, 1.0, 0.0]),
            ([0, 2, 3, 1], [0.0, 0.0, -1.0]),
            ([4, 5, 7, 6], [0.0, 0.0, 1.0]),
        ];
        let mut mesh = Self::default();
        for (face, (corners, normal)) in FACES.iter().enumerate() {
            let base = mesh.positions.len() as u32;
            for &c in corners {
                mesh.positions.push(corner(c));
                mesh.normals.push(Vector3::from(*normal));
            }
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            mesh.face_ids.extend_from_slice(&[face as u32; 2]);
        }
        // The twelve edges join corners that differ in exactly one coordinate bit.
        let mut id = 0;
        for a in 0..8usize {
            for bit in [1, 2, 4] {
                if a & bit == 0 {
                    mesh.edges.push(EdgePolyline {
                        id,
                        points: vec![corner(a), corner(a | bit)],
                    });
                    id += 1;
                }
            }
        }
        mesh.vertices = (0..8)
            .map(|i| VertexMarker {
                id: i as u32,
                position: corner(i),
            })
            .collect();
        mesh
    }

    /// A cylinder of `radius` and `height` standing on `base` along +`axis_index` (0 = X,
    /// 1 = Y, 2 = Z), with `segments` facets around. Faces: 0 = side, 1 = top cap,
    /// 2 = bottom cap. Edges: 0 = top circle, 1 = bottom circle.
    pub fn cylinder(
        base: Point3,
        radius: f64,
        height: f64,
        axis_index: usize,
        segments: u32,
    ) -> Self {
        let segments = segments.max(3);
        let axis = axis_index.min(2);
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let point = |angle: f64, h: f64| {
            let mut p = base;
            p[u] += radius * angle.cos();
            p[v] += radius * angle.sin();
            p[axis] += h;
            p
        };
        let radial = |angle: f64| {
            let mut n = Vector3::zeros();
            n[u] = angle.cos();
            n[v] = angle.sin();
            n
        };
        let mut axis_dir = Vector3::zeros();
        axis_dir[axis] = 1.0;
        let angle = |i: u32| std::f64::consts::TAU * f64::from(i) / f64::from(segments);

        let mut mesh = Self::default();
        // Side: a strip of quads with smooth normals.
        for i in 0..=segments {
            let a = angle(i);
            mesh.positions.push(point(a, 0.0));
            mesh.positions.push(point(a, height));
            mesh.normals.push(radial(a));
            mesh.normals.push(radial(a));
        }
        for i in 0..segments {
            let b = 2 * i;
            mesh.indices
                .extend_from_slice(&[b, b + 2, b + 3, b, b + 3, b + 1]);
            mesh.face_ids.extend_from_slice(&[0, 0]);
        }
        // Caps: triangle fans around a centre vertex.
        for (face, h, normal) in [(1u32, height, axis_dir), (2u32, 0.0, -axis_dir)] {
            let centre = mesh.positions.len() as u32;
            mesh.positions.push(point(0.0, h) - radial(0.0) * radius);
            mesh.normals.push(normal);
            for i in 0..segments {
                mesh.positions.push(point(angle(i), h));
                mesh.normals.push(normal);
            }
            for i in 0..segments {
                let a = centre + 1 + i;
                let b = centre + 1 + (i + 1) % segments;
                // Keep counter-clockwise winding seen from outside.
                if face == 1 {
                    mesh.indices.extend_from_slice(&[centre, a, b]);
                } else {
                    mesh.indices.extend_from_slice(&[centre, b, a]);
                }
                mesh.face_ids.push(face);
            }
        }
        for (id, h) in [(0, height), (1, 0.0)] {
            mesh.edges.push(EdgePolyline {
                id,
                points: (0..=segments).map(|i| point(angle(i), h)).collect(),
            });
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuboid_is_valid_and_closed() {
        let mesh = MeshData::cuboid(Point3::new(-1.0, -2.0, -3.0), Point3::new(1.0, 2.0, 3.0));
        mesh.validate().unwrap();
        assert_eq!(mesh.triangle_count(), 12);
        assert_eq!(mesh.edges.len(), 12);
        assert_eq!(mesh.vertices.len(), 8);
        let (lo, hi) = mesh.bounds().unwrap();
        assert_eq!(lo, Point3::new(-1.0, -2.0, -3.0));
        assert_eq!(hi, Point3::new(1.0, 2.0, 3.0));
        // Every triangle's winding agrees with its face normal (outward).
        for (t, tri) in mesh.indices.chunks(3).enumerate() {
            let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[tri[k] as usize]);
            let n = (b - a).cross(&(c - a));
            assert!(
                n.dot(&mesh.normals[tri[0] as usize]) > 0.0,
                "triangle {t} faces inward"
            );
        }
    }

    #[test]
    fn cylinder_is_valid_and_outward() {
        let mesh = MeshData::cylinder(Point3::origin(), 2.0, 5.0, 2, 24);
        mesh.validate().unwrap();
        assert_eq!(mesh.triangle_count(), 24 * 2 + 24 * 2);
        for tri in mesh.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[tri[k] as usize]);
            let centroid = (a.coords + b.coords + c.coords) / 3.0;
            let n = (b - a).cross(&(c - a));
            let outward = Vector3::new(centroid.x, centroid.y, centroid.z - 2.5);
            assert!(n.dot(&outward) > 0.0);
        }
    }

    #[test]
    fn validate_rejects_bad_meshes() {
        let good = MeshData::cuboid(Point3::origin(), Point3::new(1.0, 1.0, 1.0));
        let mut m = good.clone();
        m.normals.pop();
        assert!(matches!(m.validate(), Err(MeshError::NormalCount { .. })));
        let mut m = good.clone();
        m.indices.pop();
        assert_eq!(m.validate(), Err(MeshError::NotTriangles(35)));
        let mut m = good.clone();
        m.indices[0] = 99;
        assert!(matches!(
            m.validate(),
            Err(MeshError::IndexOutOfRange { index: 99, .. })
        ));
        let mut m = good.clone();
        m.face_ids.pop();
        assert!(matches!(m.validate(), Err(MeshError::FaceIdCount { .. })));
        let mut m = good.clone();
        m.edges[3].points.truncate(1);
        assert_eq!(m.validate(), Err(MeshError::DegenerateEdge(3)));
        let mut m = good;
        m.positions[0].x = f64::NAN;
        assert_eq!(m.validate(), Err(MeshError::NonFinite));
    }

    #[test]
    fn empty_mesh_has_no_bounds() {
        assert_eq!(MeshData::default().bounds(), None);
        MeshData::default().validate().unwrap();
    }
}
