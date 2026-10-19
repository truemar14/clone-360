//! The ViewCube: an orientation cube in the top-right corner of the viewport whose faces,
//! edges and corners are clickable shortcuts to 26 view directions.
//!
//! The cube lives in *cube coordinates* `(right, up, front)` and turns with the camera.
//! Each face is split into a 3×3 grid: the centre cell is the face's view, the side cells
//! are the edge views between two faces and the corner cells the corner views between
//! three, exactly like Fusion's cube. Labels are drawn with a small built-in stroke font so
//! the cube renders the same everywhere, including headless.

use glam::{DMat3, DMat4, DVec2, DVec3, Vec3};

use crate::camera::Camera;

/// Side length of the cube widget in logical points.
pub const VIEW_CUBE_SIZE: f32 = 110.0;
/// Gap between the widget and the viewport's top-right corner in logical points.
pub const VIEW_CUBE_MARGIN: f32 = 6.0;
/// Where face centre cells end and edge/corner cells begin, in cube units (faces span -1..1).
const INNER: f64 = 0.55;
/// Cube scale inside its square viewport (the cube's diagonal is √3).
const SCALE: f64 = 0.52;

/// A clickable part of the cube: the view direction in cube coordinates, each component
/// -1, 0 or 1. One non-zero component is a face, two an edge, three a corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CubeRegion(pub [i8; 3]);

impl CubeRegion {
    /// The direction from the target towards the eye for this region's view, in cube
    /// coordinates (pass to [`Camera::animate_to_direction`]).
    pub fn direction(self) -> DVec3 {
        DVec3::new(
            f64::from(self.0[0]),
            f64::from(self.0[1]),
            f64::from(self.0[2]),
        )
    }
}

/// The cube widget's square in pixels within a target of `size` pixels: `(x, y, side)`
/// from the top-left corner.
pub fn view_cube_rect(size: [u32; 2], pixels_per_point: f32) -> (f32, f32, f32) {
    let side = (VIEW_CUBE_SIZE * pixels_per_point)
        .min(size[0] as f32)
        .min(size[1] as f32);
    let margin = VIEW_CUBE_MARGIN * pixels_per_point;
    (
        (size[0] as f32 - side - margin).max(0.0),
        margin.min(size[1] as f32 - side).max(0.0),
        side,
    )
}

/// Cube coordinates → the cube widget's clip space (x, y in -1..1; z towards the viewer).
pub(crate) fn cube_matrix(camera: &Camera) -> DMat4 {
    let rotation = DMat3::from_quat(camera.rotation.inverse()) * camera.cube_to_world();
    DMat4::from_mat3(DMat3::from_diagonal(DVec3::splat(SCALE)) * rotation)
}

/// Which part of the cube is under `cursor` (pixels from the target's top-left), if any.
pub fn view_cube_hit(
    camera: &Camera,
    cursor: DVec2,
    size: [u32; 2],
    pixels_per_point: f32,
) -> Option<CubeRegion> {
    let (x, y, side) = view_cube_rect(size, pixels_per_point);
    let local = (cursor - DVec2::new(f64::from(x), f64::from(y))) / f64::from(side);
    if !(0.0..=1.0).contains(&local.x) || !(0.0..=1.0).contains(&local.y) {
        return None;
    }
    let ndc = DVec2::new(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0);
    let inv = cube_matrix(camera).inverse();
    let origin = inv.transform_point3(DVec3::new(ndc.x, ndc.y, 10.0));
    let dir = inv.transform_vector3(DVec3::NEG_Z);
    // Slab test against the cube [-1, 1]^3.
    let inv_dir = dir.recip();
    let t0 = (DVec3::NEG_ONE - origin) * inv_dir;
    let t1 = (DVec3::ONE - origin) * inv_dir;
    let near = t0.min(t1).max_element();
    let far = t0.max(t1).min_element();
    if near > far {
        return None;
    }
    Some(region_at(origin + dir * near))
}

/// The region containing a point on the cube's surface.
fn region_at(p: DVec3) -> CubeRegion {
    let a = p.abs();
    let axis = if a.x >= a.y && a.x >= a.z {
        0
    } else if a.y >= a.z {
        1
    } else {
        2
    };
    let mut r = [0i8; 3];
    for k in 0..3 {
        if k == axis || p[k].abs() > INNER {
            r[k] = if p[k] >= 0.0 { 1 } else { -1 };
        }
    }
    CubeRegion(r)
}

/// A vertex of the cube faces as uploaded to the GPU.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct CubeVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
}

fn axis(k: usize) -> DVec3 {
    DVec3::AXES[k]
}

/// Triangles for the six faces, 3×3 cells each, coloured by hover state. `face` and
/// `hover` colours are linear RGBA.
pub(crate) fn face_vertices(
    hovered: Option<CubeRegion>,
    face: [f32; 4],
    hover: [f32; 4],
) -> Vec<CubeVertex> {
    let cuts = [-1.0, -INNER, INNER, 1.0];
    let mut out = Vec::with_capacity(6 * 9 * 6);
    for a in 0..3 {
        for sign in [1.0, -1.0] {
            let n = axis(a) * sign;
            let (mut u, mut v) = (axis((a + 1) % 3), axis((a + 2) % 3));
            if sign < 0.0 {
                std::mem::swap(&mut u, &mut v);
            }
            for i in 0..3 {
                for j in 0..3 {
                    let (u0, u1, v0, v1) = (cuts[i], cuts[i + 1], cuts[j], cuts[j + 1]);
                    let centre = n + u * (u0 + u1) * 0.5 + v * (v0 + v1) * 0.5;
                    let color = if hovered == Some(region_at(centre)) {
                        hover
                    } else {
                        face
                    };
                    let corner = |s: f64, t: f64| CubeVertex {
                        position: (n + u * s + v * t).as_vec3().to_array(),
                        normal: n.as_vec3().to_array(),
                        color,
                    };
                    let q = [
                        corner(u0, v0),
                        corner(u1, v0),
                        corner(u1, v1),
                        corner(u0, v1),
                    ];
                    out.extend_from_slice(&[q[0], q[1], q[2], q[0], q[2], q[3]]);
                }
            }
        }
    }
    out
}

/// Line segments (in cube coordinates) for the cube outline and the labels of the faces
/// that point towards the viewer.
pub(crate) fn line_segments(camera: &Camera) -> Vec<(Vec3, Vec3)> {
    let m = cube_matrix(camera);
    let facing = |n: DVec3| m.transform_vector3(n).z > 1e-3;
    let mut out = Vec::new();
    // Outline: edges between two faces, drawn if either face is visible.
    for a in 0..3 {
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        for sb in [-1.0, 1.0] {
            for sc in [-1.0, 1.0] {
                if facing(axis(b) * sb) || facing(axis(c) * sc) {
                    let base = axis(b) * sb + axis(c) * sc;
                    out.push(((base - axis(a)).as_vec3(), (base + axis(a)).as_vec3()));
                }
            }
        }
    }
    let labels: [(DVec3, DVec3, &str); 6] = [
        (DVec3::Y, DVec3::NEG_Z, "TOP"),
        (DVec3::NEG_Y, DVec3::Z, "BOTTOM"),
        (DVec3::Z, DVec3::Y, "FRONT"),
        (DVec3::NEG_Z, DVec3::Y, "BACK"),
        (DVec3::X, DVec3::Y, "RIGHT"),
        (DVec3::NEG_X, DVec3::Y, "LEFT"),
    ];
    for (n, up, text) in labels {
        if !facing(n) {
            continue;
        }
        let right = up.cross(n);
        for (p, q) in text_segments(text) {
            let place = |s: [f64; 2]| (n + right * s[0] + up * s[1]).as_vec3();
            out.push((place(p), place(q)));
        }
    }
    out
}

/// Glyphs on a 4×6 grid (x right, y up) as polylines.
fn glyph(c: char) -> &'static [&'static [(u8, u8)]] {
    match c {
        'A' => &[&[(0, 0), (2, 6), (4, 0)], &[(1, 3), (3, 3)]],
        'B' => &[
            &[(0, 0), (0, 6), (3, 6), (4, 5), (4, 4), (3, 3), (0, 3)],
            &[(3, 3), (4, 2), (4, 1), (3, 0), (0, 0)],
        ],
        'C' => &[&[
            (4, 1),
            (3, 0),
            (1, 0),
            (0, 1),
            (0, 5),
            (1, 6),
            (3, 6),
            (4, 5),
        ]],
        'E' => &[&[(4, 0), (0, 0), (0, 6), (4, 6)], &[(0, 3), (3, 3)]],
        'F' => &[&[(0, 0), (0, 6), (4, 6)], &[(0, 3), (3, 3)]],
        'G' => &[&[
            (4, 5),
            (3, 6),
            (1, 6),
            (0, 5),
            (0, 1),
            (1, 0),
            (3, 0),
            (4, 1),
            (4, 3),
            (2, 3),
        ]],
        'H' => &[&[(0, 0), (0, 6)], &[(4, 0), (4, 6)], &[(0, 3), (4, 3)]],
        'I' => &[&[(2, 0), (2, 6)], &[(1, 0), (3, 0)], &[(1, 6), (3, 6)]],
        'K' => &[&[(0, 0), (0, 6)], &[(4, 6), (0, 2)], &[(1, 3), (4, 0)]],
        'L' => &[&[(0, 6), (0, 0), (4, 0)]],
        'M' => &[&[(0, 0), (0, 6), (2, 3), (4, 6), (4, 0)]],
        'N' => &[&[(0, 0), (0, 6), (4, 0), (4, 6)]],
        'O' => &[&[
            (1, 0),
            (3, 0),
            (4, 1),
            (4, 5),
            (3, 6),
            (1, 6),
            (0, 5),
            (0, 1),
            (1, 0),
        ]],
        'P' => &[&[(0, 0), (0, 6), (3, 6), (4, 5), (4, 4), (3, 3), (0, 3)]],
        'R' => &[
            &[(0, 0), (0, 6), (3, 6), (4, 5), (4, 4), (3, 3), (0, 3)],
            &[(2, 3), (4, 0)],
        ],
        'T' => &[&[(0, 6), (4, 6)], &[(2, 6), (2, 0)]],
        _ => &[],
    }
}

/// Segments of `text` centred on the origin, in face units, at most 1.5 wide.
fn text_segments(text: &str) -> Vec<([f64; 2], [f64; 2])> {
    const ADVANCE: f64 = 6.0;
    let width = ADVANCE * text.chars().count() as f64 - 2.0;
    let scale = (1.5 / width).min(0.065);
    let mut out = Vec::new();
    for (i, c) in text.chars().enumerate() {
        let x0 = i as f64 * ADVANCE - width * 0.5;
        for line in glyph(c) {
            for pair in line.windows(2) {
                let pt =
                    |(x, y): (u8, u8)| [(x0 + f64::from(x)) * scale, (f64::from(y) - 3.0) * scale];
                out.push((pt(pair[0]), pt(pair[1])));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::StandardView;

    const SIZE: [u32; 2] = [800, 600];

    fn centre_of_cube() -> DVec2 {
        let (x, y, side) = view_cube_rect(SIZE, 1.0);
        DVec2::new(f64::from(x + side / 2.0), f64::from(y + side / 2.0))
    }

    #[test]
    fn rect_sits_in_top_right() {
        let (x, y, side) = view_cube_rect(SIZE, 1.0);
        assert_eq!(side, VIEW_CUBE_SIZE);
        assert_eq!(x + side + VIEW_CUBE_MARGIN, 800.0);
        assert_eq!(y, VIEW_CUBE_MARGIN);
        let (_, _, tiny) = view_cube_rect([50, 40], 2.0);
        assert!(tiny <= 40.0);
    }

    #[test]
    fn clicking_the_centre_hits_the_facing_face() {
        let mut camera = Camera::new();
        for (view, expected) in [
            (StandardView::Front, [0, 0, 1]),
            (StandardView::Top, [0, 1, 0]),
            (StandardView::Right, [1, 0, 0]),
            (StandardView::Back, [0, 0, -1]),
            (StandardView::Home, [1, 1, 1]),
        ] {
            camera.set_view(view);
            let hit = view_cube_hit(&camera, centre_of_cube(), SIZE, 1.0);
            assert_eq!(hit, Some(CubeRegion(expected)), "{view:?}");
        }
    }

    #[test]
    fn edges_and_corners_from_the_front() {
        let mut camera = Camera::new();
        camera.set_view(StandardView::Front);
        let (_, _, side) = view_cube_rect(SIZE, 1.0);
        let c = centre_of_cube();
        // The front face spans ±SCALE of the half side; 0.8 of that is in an edge cell.
        let reach = f64::from(side) * 0.5 * SCALE * 0.8;
        assert_eq!(
            view_cube_hit(&camera, c + DVec2::new(0.0, -reach), SIZE, 1.0),
            Some(CubeRegion([0, 1, 1]))
        );
        assert_eq!(
            view_cube_hit(&camera, c + DVec2::new(reach, reach), SIZE, 1.0),
            Some(CubeRegion([1, -1, 1]))
        );
        assert_eq!(
            view_cube_hit(&camera, DVec2::new(5.0, 5.0), SIZE, 1.0),
            None
        );
        // A corner of the widget square outside the cube silhouette misses.
        let (x, y, _) = view_cube_rect(SIZE, 1.0);
        assert_eq!(
            view_cube_hit(
                &camera,
                DVec2::new(f64::from(x) + 1.0, f64::from(y) + 1.0),
                SIZE,
                1.0
            ),
            None
        );
    }

    #[test]
    fn clicking_a_region_animates_to_its_view() {
        let mut camera = Camera::new();
        camera.set_view(StandardView::Front);
        let region = view_cube_hit(&camera, centre_of_cube(), SIZE, 1.0).unwrap();
        camera.set_view(StandardView::Top);
        camera.animate_to_direction(region.direction(), 0.2);
        while camera.update(0.05) {}
        assert!((camera.forward() - DVec3::NEG_Z).length() < 1e-9);
    }

    #[test]
    fn geometry_counts() {
        let faces = face_vertices(Some(CubeRegion([0, 0, 1])), [1.0; 4], [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(faces.len(), 6 * 9 * 6);
        let hovered = faces
            .iter()
            .filter(|v| v.color == [0.0, 0.0, 1.0, 1.0])
            .count();
        assert_eq!(hovered, 6, "exactly one cell is highlighted");
        let mut camera = Camera::new();
        camera.set_view(StandardView::Front);
        let segs = line_segments(&camera);
        // From the front only the front face is visible: 4 outline edges plus "FRONT".
        let front_label = text_segments("FRONT").len();
        assert_eq!(segs.len(), 4 + front_label);
        assert!(
            text_segments("BOTTOM")
                .iter()
                .all(|(a, b)| a[0].abs() <= 0.75 && b[0].abs() <= 0.75)
        );
    }
}
