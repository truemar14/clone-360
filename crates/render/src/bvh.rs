//! A bounding-volume hierarchy over a mesh's triangles, for CPU ray-cast picking.
//!
//! Built with a binned surface-area heuristic, stored as a flat array of nodes in
//! depth-first order. Coordinates are the mesh's origin-relative `f32` positions, so
//! precision does not depend on where the body sits in model space.

use glam::Vec3;

use crate::scene::GpuVertex;

const LEAF_SIZE: usize = 4;
const BINS: usize = 12;

#[derive(Debug, Clone, Copy)]
struct Node {
    min: Vec3,
    max: Vec3,
    /// For a leaf: first triangle in `order`. For an inner node: index of the right child
    /// (the left child is always the next node).
    offset: u32,
    /// Triangle count for a leaf; zero for an inner node.
    count: u32,
}

/// A ray in the mesh's local coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ray {
    pub origin: Vec3,
    pub dir: Vec3,
}

/// The nearest triangle a ray hits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RayHit {
    /// Ray parameter: hit point = origin + t * dir.
    pub t: f32,
    /// Triangle index into the mesh's index buffer (in units of triangles).
    pub triangle: u32,
}

/// See the [module docs](self).
#[derive(Debug, Default)]
pub(crate) struct Bvh {
    nodes: Vec<Node>,
    /// Triangle indices, permuted so that each leaf's triangles are contiguous.
    order: Vec<u32>,
    triangles: Vec<[Vec3; 3]>,
}

impl Bvh {
    pub fn build(vertices: &[GpuVertex], indices: &[u32]) -> Self {
        let triangles: Vec<[Vec3; 3]> = indices
            .chunks_exact(3)
            .map(|t| {
                t.iter()
                    .map(|&i| Vec3::from(vertices[i as usize].position))
                    .collect::<Vec<_>>()
            })
            .map(|v| [v[0], v[1], v[2]])
            .collect();
        let centroids: Vec<Vec3> = triangles
            .iter()
            .map(|t| (t[0] + t[1] + t[2]) / 3.0)
            .collect();
        let mut bvh = Self {
            nodes: Vec::with_capacity(2 * triangles.len() / LEAF_SIZE + 1),
            order: (0..triangles.len() as u32).collect(),
            triangles,
        };
        if !bvh.triangles.is_empty() {
            bvh.build_node(&centroids, 0, bvh.order.len());
        }
        bvh
    }

    fn bounds_of(&self, range: &[u32]) -> (Vec3, Vec3) {
        range
            .iter()
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), &t| {
                let tri = &self.triangles[t as usize];
                (
                    lo.min(tri[0]).min(tri[1]).min(tri[2]),
                    hi.max(tri[0]).max(tri[1]).max(tri[2]),
                )
            })
    }

    fn build_node(&mut self, centroids: &[Vec3], start: usize, end: usize) -> usize {
        let (min, max) = self.bounds_of(&self.order[start..end]);
        let node = self.nodes.len();
        self.nodes.push(Node {
            min,
            max,
            offset: start as u32,
            count: (end - start) as u32,
        });
        if end - start <= LEAF_SIZE {
            return node;
        }
        let Some(mid) = self.split(centroids, start, end) else {
            return node;
        };
        self.build_node(centroids, start, mid);
        let right = self.build_node(centroids, mid, end);
        self.nodes[node].offset = right as u32;
        self.nodes[node].count = 0;
        node
    }

    /// Partition `order[start..end]` with a binned SAH split; returns the split point, or
    /// `None` if a leaf is cheaper.
    fn split(&mut self, centroids: &[Vec3], start: usize, end: usize) -> Option<usize> {
        let range = &self.order[start..end];
        let (cmin, cmax) =
            range
                .iter()
                .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), &t| {
                    let c = centroids[t as usize];
                    (lo.min(c), hi.max(c))
                });
        let extent = cmax - cmin;
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };
        if extent[axis] <= 0.0 {
            // All centroids coincide; split in the middle to keep leaves small.
            return Some(start + (end - start) / 2);
        }
        let bin_of = |c: Vec3| {
            (((c[axis] - cmin[axis]) / extent[axis] * BINS as f32) as usize).min(BINS - 1)
        };
        let mut counts = [0usize; BINS];
        let mut boxes = [(Vec3::INFINITY, Vec3::NEG_INFINITY); BINS];
        for &t in range {
            let b = bin_of(centroids[t as usize]);
            counts[b] += 1;
            let tri = &self.triangles[t as usize];
            boxes[b].0 = boxes[b].0.min(tri[0]).min(tri[1]).min(tri[2]);
            boxes[b].1 = boxes[b].1.max(tri[0]).max(tri[1]).max(tri[2]);
        }
        let area = |(lo, hi): (Vec3, Vec3)| {
            let d = (hi - lo).max(Vec3::ZERO);
            d.x * d.y + d.y * d.z + d.z * d.x
        };
        let merge = |a: (Vec3, Vec3), b: (Vec3, Vec3)| (a.0.min(b.0), a.1.max(b.1));
        let mut best = (f32::INFINITY, 0);
        for split in 1..BINS {
            let (left, right) = boxes.split_at(split);
            let (nl, nr): (usize, usize) =
                (counts[..split].iter().sum(), counts[split..].iter().sum());
            if nl == 0 || nr == 0 {
                continue;
            }
            let bl = left
                .iter()
                .copied()
                .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), merge);
            let br = right
                .iter()
                .copied()
                .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), merge);
            let cost = area(bl) * nl as f32 + area(br) * nr as f32;
            if cost < best.0 {
                best = (cost, split);
            }
        }
        if best.1 == 0 {
            return Some(start + (end - start) / 2);
        }
        let range = &mut self.order[start..end];
        let mut i = 0;
        for j in 0..range.len() {
            if bin_of(centroids[range[j] as usize]) < best.1 {
                range.swap(i, j);
                i += 1;
            }
        }
        Some(start + i)
    }

    /// The nearest triangle hit by `ray` with `t` in `(0, t_max)`. Back faces count: a
    /// picking ray should hit a body's inside if the camera is inside it.
    pub fn intersect(&self, ray: Ray, t_max: f32) -> Option<RayHit> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = ray.dir.recip();
        let mut best: Option<RayHit> = None;
        let mut limit = t_max;
        let mut stack = Vec::with_capacity(64);
        stack.push(0usize);
        while let Some(n) = stack.pop() {
            let node = self.nodes[n];
            if slab(ray.origin, inv, node.min, node.max) >= limit {
                continue;
            }
            if node.count > 0 {
                let first = node.offset as usize;
                for &t in &self.order[first..first + node.count as usize] {
                    if let Some(d) = triangle_hit(ray, &self.triangles[t as usize])
                        && d < limit
                    {
                        limit = d;
                        best = Some(RayHit { t: d, triangle: t });
                    }
                }
            } else {
                stack.push(node.offset as usize);
                stack.push(n + 1);
            }
        }
        best
    }

    #[cfg(test)]
    fn depth(&self) -> usize {
        fn walk(nodes: &[Node], n: usize) -> usize {
            if nodes[n].count > 0 {
                1
            } else {
                1 + walk(nodes, n + 1).max(walk(nodes, nodes[n].offset as usize))
            }
        }
        if self.nodes.is_empty() {
            0
        } else {
            walk(&self.nodes, 0)
        }
    }
}

/// Entry distance of a ray into a box, or infinity if it misses.
fn slab(origin: Vec3, inv_dir: Vec3, min: Vec3, max: Vec3) -> f32 {
    let t0 = (min - origin) * inv_dir;
    let t1 = (max - origin) * inv_dir;
    let near = t0.min(t1).max_element().max(0.0);
    let far = t0.max(t1).min_element();
    // NaN (0 * inf on a slab boundary) compares false, so treat it as a hit.
    if near <= far || near.is_nan() || far.is_nan() {
        near
    } else {
        f32::INFINITY
    }
}

/// Möller–Trumbore ray/triangle intersection, two-sided.
fn triangle_hit(ray: Ray, tri: &[Vec3; 3]) -> Option<f32> {
    let e1 = tri[1] - tri[0];
    let e2 = tri[2] - tri[0];
    let p = ray.dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < f32::MIN_POSITIVE {
        return None;
    }
    let inv_det = 1.0 / det;
    let s = ray.origin - tri[0];
    let u = s.dot(p) * inv_det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = ray.dir.dot(q) * inv_det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv_det;
    (t > 0.0).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid_mesh(n: u32) -> (Vec<GpuVertex>, Vec<u32>) {
        // An n x n grid of quads in the z = 0 plane spanning [0, n] x [0, n].
        let mut vertices = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                vertices.push(GpuVertex {
                    position: [x as f32, y as f32, 0.0],
                    normal: [0, 0, 32767, 0],
                });
            }
        }
        let mut indices = Vec::new();
        let at = |x: u32, y: u32| y * (n + 1) + x;
        for y in 0..n {
            for x in 0..n {
                indices.extend_from_slice(&[at(x, y), at(x + 1, y), at(x + 1, y + 1)]);
                indices.extend_from_slice(&[at(x, y), at(x + 1, y + 1), at(x, y + 1)]);
            }
        }
        (vertices, indices)
    }

    fn brute_force(v: &[GpuVertex], idx: &[u32], ray: Ray) -> Option<RayHit> {
        let mut best: Option<RayHit> = None;
        for (t, tri) in idx.chunks(3).enumerate() {
            let tri = [0, 1, 2].map(|k| Vec3::from(v[tri[k] as usize].position));
            if let Some(d) = triangle_hit(ray, &tri)
                && best.is_none_or(|b| d < b.t)
            {
                best = Some(RayHit {
                    t: d,
                    triangle: t as u32,
                });
            }
        }
        best
    }

    #[test]
    fn matches_brute_force_on_a_grid() {
        let (v, idx) = grid_mesh(40);
        let bvh = Bvh::build(&v, &idx);
        assert!(bvh.depth() < 20, "depth {}", bvh.depth());
        let mut seed = 12345u32;
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        for _ in 0..500 {
            let origin = Vec3::new(rand() * 44.0 - 2.0, rand() * 44.0 - 2.0, 5.0);
            let dir = Vec3::new(rand() - 0.5, rand() - 0.5, -1.0).normalize();
            let ray = Ray { origin, dir };
            let a = bvh.intersect(ray, f32::INFINITY);
            let b = brute_force(&v, &idx, ray);
            match (a, b) {
                (None, None) => {}
                (Some(a), Some(b)) => assert!((a.t - b.t).abs() < 1e-4),
                other => panic!("mismatch {other:?} for {ray:?}"),
            }
        }
    }

    #[test]
    fn respects_t_max_and_empty() {
        let (v, idx) = grid_mesh(2);
        let bvh = Bvh::build(&v, &idx);
        let ray = Ray {
            origin: Vec3::new(0.5, 0.5, 3.0),
            dir: Vec3::NEG_Z,
        };
        assert_eq!(bvh.intersect(ray, 10.0).map(|h| h.t), Some(3.0));
        assert!(bvh.intersect(ray, 2.0).is_none());
        assert!(Bvh::build(&[], &[]).intersect(ray, 10.0).is_none());
    }

    #[test]
    fn axis_aligned_rays_hit() {
        // Rays parallel to a slab must not be rejected because of inf/NaN arithmetic.
        let (v, idx) = grid_mesh(4);
        let bvh = Bvh::build(&v, &idx);
        let ray = Ray {
            origin: Vec3::new(1.0, 1.5, 1.0),
            dir: Vec3::NEG_Z,
        };
        assert!(bvh.intersect(ray, f32::INFINITY).is_some());
    }
}
