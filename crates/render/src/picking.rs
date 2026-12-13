//! Picking: which face, edge, vertex or curve is under a screen position.
//!
//! Picking runs on the CPU against the scene's own data, so it needs no GPU round trip
//! and is exact: faces are found by casting the cursor ray through each body's BVH;
//! edges, vertices and curves are found by their distance to the ray in pixels, and
//! count only if no face is in front of them. Like Fusion, a vertex or edge near the
//! cursor wins over the face behind it.

use glam::{DMat4, DVec2, DVec3, Vec3};

use crate::bvh::Ray;
use crate::camera::{Camera, Projection};
use crate::scene::{GpuSegment, Scene, SceneItem, SectionPlane};

/// Picking tolerances and filters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickOptions {
    /// How close (in pixels) the cursor must be to an edge or curve.
    pub edge_tolerance: f64,
    /// How close (in pixels) the cursor must be to a vertex.
    pub vertex_tolerance: f64,
    /// Consider faces.
    pub faces: bool,
    /// Consider body edges.
    pub edges: bool,
    /// Consider body vertices.
    pub vertices: bool,
    /// Consider curve sets.
    pub curves: bool,
}

impl Default for PickOptions {
    fn default() -> Self {
        Self {
            edge_tolerance: 5.0,
            vertex_tolerance: 7.0,
            faces: true,
            edges: true,
            vertices: true,
            curves: true,
        }
    }
}

/// What picking found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickHit {
    /// The picked item.
    pub item: SceneItem,
    /// The picked point in model space (on the face, or the closest point on the edge).
    pub point: DVec3,
    /// Distance from the eye along the view direction.
    pub depth: f64,
    /// Distance from the cursor in pixels (0 for faces).
    pub pixel_distance: f64,
    /// Face normal at the hit in model space (faces only).
    pub normal: Option<DVec3>,
}

/// A picking ray in model space with helpers to measure screen distance.
struct PickRay<'a> {
    origin: DVec3,
    dir: DVec3,
    camera: &'a Camera,
    viewport: DVec2,
}

impl PickRay<'_> {
    fn depth(&self, p: DVec3) -> f64 {
        (p - self.camera.eye()).dot(self.camera.forward())
    }

    /// Distance in pixels between the ray and a point.
    fn pixel_distance(&self, p: DVec3) -> f64 {
        let along = (p - self.origin).dot(self.dir);
        let off = (p - (self.origin + self.dir * along)).length();
        off / self
            .camera
            .pixel_size(self.depth(p), self.viewport)
            .max(1e-300)
    }

    /// The point on segment `a..b` closest to the ray.
    fn closest_on_segment(&self, a: DVec3, b: DVec3) -> DVec3 {
        let u = b - a;
        let w = a - self.origin;
        let (uu, ud, uw, dw) = (u.dot(u), u.dot(self.dir), u.dot(w), self.dir.dot(w));
        let denom = uu - ud * ud;
        let s = if uu <= 0.0 {
            0.0
        } else if denom.abs() < 1e-12 * uu {
            // Parallel: any point works; take the nearer endpoint's projection.
            0.0
        } else {
            ((ud * dw - uw) / denom).clamp(0.0, 1.0)
        };
        a + u * s
    }

    fn param(&self, p: DVec3) -> f64 {
        (p - self.origin).dot(self.dir)
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    hit: PickHit,
    /// Lower wins: vertices 0, edges/curves 1, faces 2.
    rank: u8,
    param: f64,
}

fn better(a: &Candidate, b: &Candidate) -> bool {
    (a.rank, a.hit.pixel_distance, a.param) < (b.rank, b.hit.pixel_distance, b.param)
}

/// Find the item under `cursor` (pixels from the top-left of a `viewport`-sized view).
pub fn pick(
    scene: &Scene,
    camera: &Camera,
    cursor: DVec2,
    viewport: DVec2,
    options: &PickOptions,
) -> Option<PickHit> {
    let bounds = scene.bounds()?;
    let (mut origin, dir) = camera.ray(cursor, viewport);
    let eye = origin;
    if camera.projection == Projection::Orthographic {
        // An orthographic eye can sit inside the model; start the ray behind everything.
        origin -= dir * (2.0 * bounds.radius() + (bounds.center() - origin).length());
    }
    let ray = PickRay {
        origin,
        dir,
        camera,
        viewport,
    };

    // How far past a section plane geometry still counts as kept: the same slack the
    // shader allows, so what lies in the plane is drawn and picked alike.
    let slack = |p: DVec3| 1e-3 + 1e-4 * (p - eye).length();
    // How far `p` lies inside the cut-away half, beyond that slack (> 0: cut away).
    let excess = |plane: &SectionPlane, p: DVec3| (p - plane.point).dot(plane.normal) - slack(p);
    // The stretch of the ray that a section plane leaves standing (all of it without one).
    let (mut t_lo, mut t_hi) = (0.0_f64, f64::INFINITY);
    if let Some(plane) = scene.section {
        let s0 = (origin - plane.point).dot(plane.normal);
        let k = dir.dot(plane.normal);
        if k.abs() < 1e-12 {
            if s0 > slack(plane.point) {
                t_hi = -1.0;
            }
        } else {
            let t_plane = -s0 / k;
            let pad = slack(origin + dir * t_plane) / k.abs();
            if k > 0.0 {
                t_hi = t_plane + pad;
            } else {
                t_lo = (t_plane - pad).max(0.0);
            }
        }
    }
    let cut = |p: DVec3| scene.section.is_some_and(|plane| excess(&plane, p) > 0.0);
    // The part of segment a–b that a section plane leaves standing.
    let kept = |a: DVec3, b: DVec3| -> Option<(DVec3, DVec3)> {
        let Some(plane) = scene.section else {
            return Some((a, b));
        };
        let (ea, eb) = (excess(&plane, a), excess(&plane, b));
        match (ea > 0.0, eb > 0.0) {
            (true, true) => None,
            (false, false) => Some((a, b)),
            _ => {
                let m = a.lerp(b, ea / (ea - eb));
                Some(if ea > 0.0 { (m, b) } else { (a, m) })
            }
        }
    };

    // Nearest face along the ray. Needed even when faces are filtered out, because it
    // decides which edges, vertices and curves are hidden.
    let mut face: Option<Candidate> = None;
    for (id, inst) in scene.instances() {
        // A section plane cuts only the instances it applies to.
        let (t_lo, t_hi) = if scene.is_sectioned(id) {
            (t_lo, t_hi)
        } else {
            (0.0, f64::INFINITY)
        };
        if !inst.style.visible || !scene.is_pickable(id) || t_hi < t_lo {
            continue;
        }
        let Some((m, mesh)) = scene.instance_matrix(inst) else {
            continue;
        };
        let inv = m.inverse();
        let start = origin + dir * t_lo;
        let local = Ray {
            origin: inv.transform_point3(start).as_vec3(),
            dir: inv.transform_vector3(dir).as_vec3(),
        };
        let t_max = (face.map_or(f64::INFINITY, |f| f.param).min(t_hi) - t_lo) as f32;
        if let Some(hit) = mesh.bvh().intersect(local, t_max) {
            let param = t_lo + f64::from(hit.t);
            let point = origin + dir * param;
            let tri = &mesh.indices[3 * hit.triangle as usize..3 * hit.triangle as usize + 3];
            let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(mesh.vertices[tri[k] as usize].position));
            let local_normal = (b - a).cross(c - a).as_dvec3();
            let mut normal = inv
                .transpose()
                .transform_vector3(local_normal)
                .normalize_or_zero();
            if normal.dot(dir) > 0.0 {
                normal = -normal;
            }
            let face_id = mesh.face_of_triangle(hit.triangle).unwrap_or(0);
            face = Some(Candidate {
                hit: PickHit {
                    item: SceneItem::Face {
                        instance: id,
                        face: face_id,
                    },
                    point,
                    depth: ray.depth(point),
                    pixel_distance: 0.0,
                    normal: Some(normal),
                },
                rank: 2,
                param,
            });
        }
    }

    // An edge or vertex counts only if it is not behind the nearest face.
    let occluded = |p: DVec3| match face {
        Some(f) => {
            let slack = 3.0 * camera.pixel_size(f.hit.depth, viewport) + f.param.abs() * 1e-5;
            ray.param(p) > f.param + slack
        }
        None => false,
    };

    let mut best = face.filter(|_| options.faces);
    let mut offer = |c: Candidate| {
        if best.as_ref().is_none_or(|b| better(&c, b)) {
            best = Some(c);
        }
    };
    let segments = |offer: &mut dyn FnMut(Candidate),
                    m: &DMat4,
                    segs: &[GpuSegment],
                    item: SceneItem,
                    sectioned: bool| {
        for s in segs {
            let a = m.transform_point3(Vec3::from(s.a).as_dvec3());
            let b = m.transform_point3(Vec3::from(s.b).as_dvec3());
            // Only the part of a cut edge that is drawn can be picked.
            let Some((a, b)) = (if sectioned { kept(a, b) } else { Some((a, b)) }) else {
                continue;
            };
            let p = ray.closest_on_segment(a, b);
            let px = ray.pixel_distance(p);
            if px <= options.edge_tolerance && ray.param(p) > 0.0 && !occluded(p) {
                offer(Candidate {
                    hit: PickHit {
                        item,
                        point: p,
                        depth: ray.depth(p),
                        pixel_distance: px,
                        normal: None,
                    },
                    rank: 1,
                    param: ray.param(p),
                });
            }
        }
    };

    for (id, inst) in scene.instances() {
        if !inst.style.visible || !scene.is_pickable(id) || !(options.edges || options.vertices) {
            continue;
        }
        let Some((m, mesh)) = scene.instance_matrix(inst) else {
            continue;
        };
        // Skip bodies whose bounding sphere is nowhere near the ray.
        if let Some(local) = mesh.local_bounds {
            let world = local.transformed(&m);
            let c = world.center();
            let reach = world.radius()
                + options.vertex_tolerance.max(options.edge_tolerance)
                    * camera.pixel_size(ray.depth(c) + world.radius(), viewport);
            if (c - (origin + dir * ray.param(c))).length() > reach {
                continue;
            }
        }
        if options.edges {
            for range in &mesh.edges.ranges {
                let item = SceneItem::Edge {
                    instance: id,
                    edge: range.id,
                };
                let sectioned = scene.is_sectioned(id);
                segments(
                    &mut offer,
                    &m,
                    mesh.edges.segments_of(*range),
                    item,
                    sectioned,
                );
            }
        }
        if options.vertices {
            for &(vertex, p) in &mesh.points {
                let p = m.transform_point3(p.as_dvec3());
                let px = ray.pixel_distance(p);
                if px <= options.vertex_tolerance
                    && ray.param(p) > 0.0
                    && !occluded(p)
                    && !(scene.is_sectioned(id) && cut(p))
                {
                    offer(Candidate {
                        hit: PickHit {
                            item: SceneItem::Vertex {
                                instance: id,
                                vertex,
                            },
                            point: p,
                            depth: ray.depth(p),
                            pixel_distance: px,
                            normal: None,
                        },
                        rank: 0,
                        param: ray.param(p),
                    });
                }
            }
        }
    }

    if options.curves {
        for (&set, entry) in &scene.curve_sets {
            if !entry.visible {
                continue;
            }
            let m = DMat4::from_translation(entry.geometry.origin);
            for range in &entry.geometry.lines.ranges {
                let item = SceneItem::Curve {
                    set,
                    curve: range.id,
                };
                segments(
                    &mut offer,
                    &m,
                    entry.geometry.lines.segments_of(*range),
                    item,
                    false,
                );
            }
        }
    }

    best.map(|c| c.hit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::StandardView;
    use crate::mesh::MeshData;
    use crate::scene::{Curve, CurveSet};
    use c360_core_math::{Point3, nalgebra};

    const VP: DVec2 = DVec2::new(800.0, 600.0);

    fn front_camera(projection: Projection) -> Camera {
        let mut c = Camera::new();
        c.projection = projection;
        c.set_view(StandardView::Front);
        c.target = DVec3::ZERO;
        c.distance = 100.0;
        c
    }

    fn scene_with_box() -> (Scene, crate::scene::InstanceId) {
        let mut scene = Scene::new();
        let id = scene
            .add_body(&MeshData::cuboid(
                Point3::new(-10.0, -10.0, -10.0),
                Point3::new(10.0, 10.0, 10.0),
            ))
            .unwrap();
        (scene, id)
    }

    #[test]
    fn picks_front_face_in_both_projections() {
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let (scene, id) = scene_with_box();
            let cam = front_camera(projection);
            let hit = pick(&scene, &cam, VP / 2.0, VP, &PickOptions::default()).unwrap();
            // Face 5 is +Z, which faces a Y-up front camera.
            assert_eq!(
                hit.item,
                SceneItem::Face {
                    instance: id,
                    face: 5
                },
                "{projection:?}"
            );
            assert!((hit.point.z - 10.0).abs() < 1e-4);
            assert!((hit.depth - 90.0).abs() < 1e-3);
            assert!((hit.normal.unwrap() - DVec3::Z).length() < 1e-6);
        }
    }

    #[test]
    fn unpickable_instances_are_skipped() {
        let (mut scene, id) = scene_with_box();
        let cam = front_camera(Projection::Perspective);
        scene.set_pickable(id, false);
        assert!(pick(&scene, &cam, VP / 2.0, VP, &PickOptions::default()).is_none());
        scene.set_pickable(id, true);
        assert!(pick(&scene, &cam, VP / 2.0, VP, &PickOptions::default()).is_some());
    }

    #[test]
    fn a_section_plane_lets_picks_through_the_cut() {
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let (mut scene, id) = scene_with_box();
            let cam = front_camera(projection);
            // Cut away the front half (towards the camera at +Z).
            scene.section = Some(SectionPlane {
                point: DVec3::ZERO,
                normal: DVec3::Z,
            });
            let hit = pick(&scene, &cam, VP / 2.0, VP, &PickOptions::default()).unwrap();
            // The ray passes the cut and meets the inside of the back face (-Z, face 4).
            assert_eq!(
                hit.item,
                SceneItem::Face {
                    instance: id,
                    face: 4
                },
                "{projection:?}"
            );
            assert!((hit.point.z + 10.0).abs() < 1e-4);
            // Cut away the back half instead: the front face is picked as usual.
            scene.section = Some(SectionPlane {
                point: DVec3::ZERO,
                normal: -DVec3::Z,
            });
            let hit = pick(&scene, &cam, VP / 2.0, VP, &PickOptions::default()).unwrap();
            assert!((hit.point.z - 10.0).abs() < 1e-4);
            // Cut away everything.
            scene.section = Some(SectionPlane {
                point: DVec3::new(0.0, 0.0, -20.0),
                normal: DVec3::Z,
            });
            assert!(pick(&scene, &cam, VP / 2.0, VP, &PickOptions::default()).is_none());

            // A face lying in the plane is kept, as the shader draws it.
            scene.section = Some(SectionPlane {
                point: DVec3::new(0.0, 0.0, 10.0),
                normal: DVec3::Z,
            });
            let hit = pick(&scene, &cam, VP / 2.0, VP, &PickOptions::default()).unwrap();
            assert!((hit.point.z - 10.0).abs() < 1e-4, "{projection:?}");

            // An edge crossing the plane is picked only on its kept side.
            scene.section = Some(SectionPlane {
                point: DVec3::ZERO,
                normal: DVec3::X,
            });
            let near_edge = |x: f64| {
                let p = cam
                    .world_to_screen(DVec3::new(x, 10.0, 10.0), VP)
                    .unwrap()
                    .truncate();
                pick(
                    &scene,
                    &cam,
                    p + DVec2::new(0.0, 3.0),
                    VP,
                    &PickOptions::default(),
                )
            };
            let kept = near_edge(-5.0).unwrap();
            assert!(matches!(kept.item, SceneItem::Edge { .. }), "{kept:?}");
            assert!(kept.point.x < 0.0);
            let cut = near_edge(5.0);
            assert!(
                !cut.is_some_and(|h| matches!(h.item, SceneItem::Edge { .. })),
                "{cut:?}"
            );
        }
    }

    #[test]
    fn misses_empty_space() {
        let (scene, _) = scene_with_box();
        let cam = front_camera(Projection::Perspective);
        assert!(
            pick(
                &scene,
                &cam,
                DVec2::new(5.0, 5.0),
                VP,
                &PickOptions::default()
            )
            .is_none()
        );
        assert!(pick(&Scene::new(), &cam, VP / 2.0, VP, &PickOptions::default()).is_none());
    }

    #[test]
    fn edge_and_vertex_win_near_the_cursor() {
        let (scene, id) = scene_with_box();
        let cam = front_camera(Projection::Perspective);
        // Screen position of the top-right-front corner (10, 10, 10).
        let corner = cam
            .world_to_screen(DVec3::splat(10.0), VP)
            .unwrap()
            .truncate();
        let hit = pick(
            &scene,
            &cam,
            corner + DVec2::new(-2.0, 2.0),
            VP,
            &PickOptions::default(),
        )
        .unwrap();
        assert!(
            matches!(hit.item, SceneItem::Vertex { instance, .. } if instance == id),
            "{hit:?}"
        );

        // Midway along the top front edge, slightly inside the face.
        let mid = cam
            .world_to_screen(DVec3::new(0.0, 10.0, 10.0), VP)
            .unwrap()
            .truncate();
        let hit = pick(
            &scene,
            &cam,
            mid + DVec2::new(0.0, 3.0),
            VP,
            &PickOptions::default(),
        )
        .unwrap();
        assert!(matches!(hit.item, SceneItem::Edge { .. }), "{hit:?}");
        assert!((hit.point - DVec3::new(0.0, 10.0, 10.0)).length() < 0.2);

        // Turning edges off falls back to the face.
        let opts = PickOptions {
            edges: false,
            ..Default::default()
        };
        let hit = pick(&scene, &cam, mid + DVec2::new(0.0, 3.0), VP, &opts).unwrap();
        assert!(matches!(hit.item, SceneItem::Face { face: 5, .. }));
    }

    #[test]
    fn hidden_edges_are_not_picked() {
        let (scene, _) = scene_with_box();
        let cam = front_camera(Projection::Perspective);
        // The back face's edges project inside the front face; they are hidden.
        let back = cam
            .world_to_screen(DVec3::new(0.0, 10.0, -10.0), VP)
            .unwrap()
            .truncate();
        let hit = pick(&scene, &cam, back, VP, &PickOptions::default()).unwrap();
        assert!(
            matches!(hit.item, SceneItem::Face { face: 5, .. }),
            "{hit:?}"
        );
    }

    #[test]
    fn instances_and_curves() {
        let (mut scene, _) = scene_with_box();
        let mesh = scene
            .instance(scene.instances().next().unwrap().0)
            .unwrap()
            .mesh;
        let moved = scene
            .add_instance(
                mesh,
                nalgebra::convert(nalgebra::Translation3::new(40.0, 0.0, 0.0)),
                Default::default(),
            )
            .unwrap();
        let curves = scene
            .add_curves(&CurveSet {
                curves: vec![Curve {
                    id: 9,
                    points: vec![
                        Point3::new(-40.0, -30.0, 0.0),
                        Point3::new(-20.0, -30.0, 0.0),
                    ],
                }],
                ..Default::default()
            })
            .unwrap();
        let cam = front_camera(Projection::Perspective);
        let at = cam
            .world_to_screen(DVec3::new(40.0, 0.0, 10.0), VP)
            .unwrap()
            .truncate();
        let hit = pick(&scene, &cam, at, VP, &PickOptions::default()).unwrap();
        assert_eq!(
            hit.item,
            SceneItem::Face {
                instance: moved,
                face: 5
            }
        );
        let at = cam
            .world_to_screen(DVec3::new(-30.0, -30.0, 0.0), VP)
            .unwrap()
            .truncate();
        let hit = pick(
            &scene,
            &cam,
            at + DVec2::new(0.0, 2.0),
            VP,
            &PickOptions::default(),
        )
        .unwrap();
        assert_eq!(
            hit.item,
            SceneItem::Curve {
                set: curves,
                curve: 9
            }
        );
    }

    #[test]
    fn curves_behind_a_body_stay_hidden_with_faces_filtered_out() {
        let (mut scene, _) = scene_with_box();
        let set = scene
            .add_curves(&CurveSet {
                curves: vec![Curve {
                    id: 1,
                    points: vec![Point3::new(-5.0, 0.0, -20.0), Point3::new(5.0, 0.0, -20.0)],
                }],
                ..Default::default()
            })
            .unwrap();
        let cam = front_camera(Projection::Perspective);
        let at = cam
            .world_to_screen(DVec3::new(0.0, 0.0, -20.0), VP)
            .unwrap()
            .truncate();
        let curves_only = PickOptions {
            faces: false,
            edges: false,
            vertices: false,
            ..Default::default()
        };
        assert_eq!(pick(&scene, &cam, at, VP, &curves_only), None);
        // Without the box in the way the curve is found.
        let id = scene.instances().next().unwrap().0;
        scene.remove_instance(id);
        let hit = pick(&scene, &cam, at, VP, &curves_only).unwrap();
        assert_eq!(hit.item, SceneItem::Curve { set, curve: 1 });
    }

    #[test]
    fn hidden_bodies_are_not_picked() {
        let (mut scene, id) = scene_with_box();
        scene.instance_mut(id).unwrap().style.visible = false;
        let cam = front_camera(Projection::Perspective);
        assert!(pick(&scene, &cam, VP / 2.0, VP, &PickOptions::default()).is_none());
    }
}
