//! Profile extraction: closed regions, holes, splitting at intersections.

use std::f64::consts::PI;

use c360_core_math::Point2;
use c360_sketch::{Entity, EntityKind, Profile, Sketch};

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1.0)
}

/// Profiles sorted by area, for order-independent checks.
fn sorted(mut profiles: Vec<Profile>) -> Vec<Profile> {
    profiles.sort_by(|a, b| a.area().total_cmp(&b.area()));
    profiles
}

#[test]
fn rectangle_is_one_profile() {
    let mut s = Sketch::default();
    let lines = s.add_rectangle(p(0.0, 0.0), p(10.0, 5.0));
    let profiles = s.profiles();
    assert_eq!(profiles.len(), 1);
    let pr = &profiles[0];
    assert!(pr.holes.is_empty());
    assert!(close(pr.area(), 50.0, 1e-12));
    assert!(pr.outer.signed_area() > 0.0);
    let mut used: Vec<_> = pr.outer.curves.iter().map(|c| c.entity).collect();
    used.sort();
    assert_eq!(used, {
        let mut l = lines.to_vec();
        l.sort();
        l
    });
    assert!(pr.contains(p(5.0, 2.5)));
    assert!(!pr.contains(p(11.0, 2.5)));
}

#[test]
fn rectangle_with_circular_hole() {
    let mut s = Sketch::default();
    s.add_rectangle(p(0.0, 0.0), p(10.0, 5.0));
    let circle = s.add_circle(p(3.0, 2.5), 1.5);
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 2, "{profiles:#?}");

    let disk = &profiles[0];
    assert!(disk.holes.is_empty());
    assert!(disk.outer.curves.iter().all(|c| c.entity == circle));
    assert!(close(disk.area(), PI * 2.25, 1e-3));

    let plate = &profiles[1];
    assert_eq!(plate.holes.len(), 1);
    assert!(plate.holes[0].signed_area() < 0.0);
    assert!(plate.holes[0].curves.iter().all(|c| c.entity == circle));
    assert!(close(plate.area(), 50.0 - PI * 2.25, 1e-3));
    assert!(plate.contains(p(8.0, 2.5)));
    assert!(!plate.contains(p(3.0, 2.5)));
    assert!(disk.contains(p(3.0, 2.5)));
}

#[test]
fn overlapping_circles_give_three_regions() {
    let mut s = Sketch::default();
    s.add_circle(p(0.0, 0.0), 1.0);
    s.add_circle(p(1.0, 0.0), 1.0);
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 3, "{profiles:#?}");
    // Lens: 2r²acos(d/2r) − (d/2)√(4r² − d²).
    let lens = 2.0 * (0.5f64).acos() - 0.5 * 3.0f64.sqrt();
    assert!(close(profiles[0].area(), lens, 1e-3));
    assert!(close(profiles[1].area(), PI - lens, 1e-3));
    assert!(close(profiles[2].area(), PI - lens, 1e-3));
    assert!(profiles.iter().all(|p| p.holes.is_empty()));
}

#[test]
fn chord_splits_a_circle_and_dangling_ends_are_ignored() {
    let mut s = Sketch::default();
    s.add_circle(p(0.0, 0.0), 2.0);
    s.add_line_between(p(-3.0, 0.5), p(3.0, 0.5));
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 2);
    let total: f64 = profiles.iter().map(Profile::area).sum();
    assert!(close(total, 4.0 * PI, 1e-3));
    assert!(profiles[1].contains(p(0.0, 0.0)));
}

#[test]
fn dividing_line_with_t_junctions_gives_two_profiles() {
    let mut s = Sketch::default();
    s.add_rectangle(p(0.0, 0.0), p(10.0, 5.0));
    s.add_line_between(p(4.0, 0.0), p(4.0, 5.0));
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 2);
    assert!(close(profiles[0].area(), 20.0, 1e-12));
    assert!(close(profiles[1].area(), 30.0, 1e-12));
}

#[test]
fn construction_open_and_dangling_geometry_is_ignored() {
    let mut s = Sketch::default();
    let lines = s.add_rectangle(p(0.0, 0.0), p(2.0, 2.0));
    for l in lines {
        s.set_construction(l, true).unwrap();
    }
    s.add_polyline(&[p(5.0, 0.0), p(6.0, 1.0), p(7.0, 0.0)], false);
    assert!(s.profiles().is_empty());

    let mut s = Sketch::default();
    let [bottom, ..] = s.add_rectangle(p(0.0, 0.0), p(2.0, 2.0));
    // A stub hanging off the outside and one poking in.
    s.add_line_between(p(1.0, 0.0), p(1.0, -1.0));
    s.add_line_between(p(0.0, 1.0), p(0.5, 1.0));
    let profiles = s.profiles();
    assert_eq!(profiles.len(), 1);
    assert!(close(profiles[0].area(), 4.0, 1e-12));
    assert!(profiles[0].outer.curves.iter().any(|c| c.entity == bottom));
}

#[test]
fn bridged_shapes_stay_separate() {
    let mut s = Sketch::default();
    s.add_rectangle(p(0.0, 0.0), p(1.0, 1.0));
    s.add_rectangle(p(3.0, 0.0), p(4.0, 1.0));
    s.add_line_between(p(1.0, 0.5), p(3.0, 0.5));
    let profiles = s.profiles();
    assert_eq!(profiles.len(), 2);
    assert!(profiles.iter().all(|p| close(p.area(), 1.0, 1e-12)));
}

#[test]
fn slot_of_lines_and_arcs() {
    let mut s = Sketch::default();
    let pts: Vec<_> = [(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (0.0, 2.0)]
        .iter()
        .map(|&(x, y)| s.add_point(p(x, y)))
        .collect();
    let c1 = s.add_point(p(4.0, 1.0));
    let c0 = s.add_point(p(0.0, 1.0));
    s.add_line(pts[0], pts[1]).unwrap();
    let arc = |center, start, end| Entity::new(EntityKind::Arc { center, start, end });
    s.add_entity(arc(c1, pts[1], pts[2])).unwrap();
    s.add_line(pts[2], pts[3]).unwrap();
    s.add_entity(arc(c0, pts[3], pts[0])).unwrap();
    let profiles = s.profiles();
    assert_eq!(profiles.len(), 1);
    assert!(close(profiles[0].area(), 8.0 + PI, 1e-3));
}

#[test]
fn nested_rings() {
    let mut s = Sketch::default();
    let c = s.add_point(p(0.0, 0.0));
    for r in [1.0, 2.0, 3.0] {
        s.add_entity(Entity::new(EntityKind::Circle {
            center: c,
            radius: r,
        }))
        .unwrap();
    }
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 3);
    assert_eq!(
        profiles.iter().map(|p| p.holes.len()).collect::<Vec<_>>(),
        [0, 1, 1]
    );
    assert!(close(profiles[0].area(), PI, 1e-3));
    assert!(close(profiles[1].area(), 3.0 * PI, 1e-3));
    assert!(close(profiles[2].area(), 5.0 * PI, 1e-3));
}

#[test]
fn tangent_line_does_not_create_regions() {
    let mut s = Sketch::default();
    s.add_circle(p(0.0, 0.0), 1.0);
    s.add_line_between(p(-2.0, 1.0), p(2.0, 1.0));
    let profiles = s.profiles();
    assert_eq!(profiles.len(), 1);
    assert!(close(profiles[0].area(), PI, 1e-3));
}

#[test]
fn circles_tangent_inside_a_circle() {
    // Two circles of radius 1 inside one of radius 2, all mutually tangent.
    let mut s = Sketch::default();
    s.add_circle(p(0.0, 0.0), 2.0);
    s.add_circle(p(-1.0, 0.0), 1.0);
    s.add_circle(p(1.0, 0.0), 1.0);
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 4, "{profiles:#?}");
    assert!(close(profiles[0].area(), PI, 1e-3));
    assert!(close(profiles[1].area(), PI, 1e-3));
    assert!(close(profiles[2].area(), PI, 1e-3));
    assert!(close(profiles[3].area(), PI, 1e-3));
}

#[test]
fn ellipse_hole_and_spline_boundary() {
    let mut s = Sketch::default();
    s.add_rectangle(p(-5.0, -5.0), p(5.0, 5.0));
    s.add_ellipse(p(0.0, 0.0), 2.0, 1.0, 0.3);
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 2);
    assert!(close(profiles[0].area(), 2.0 * PI, 1e-3));
    assert!(close(profiles[1].area(), 100.0 - 2.0 * PI, 1e-3));

    // A spline arch closed by a line.
    let mut s = Sketch::default();
    s.add_spline(&[p(0.0, 0.0), p(0.0, 2.0), p(4.0, 2.0), p(4.0, 0.0)], 3)
        .unwrap();
    s.add_line_between(p(4.0, 0.0), p(0.0, 0.0));
    let profiles = s.profiles();
    assert_eq!(profiles.len(), 1);
    // The cubic Bézier arch over a 4 × 2 control box encloses 4.8.
    assert!(
        close(profiles[0].area(), 4.8, 1e-3),
        "{}",
        profiles[0].area()
    );
}

#[test]
fn spline_crossing_a_line_is_split() {
    let mut s = Sketch::default();
    s.add_spline(&[p(0.0, -1.0), p(1.0, 3.0), p(3.0, 3.0), p(4.0, -1.0)], 3)
        .unwrap();
    s.add_line_between(p(-1.0, 0.0), p(5.0, 0.0));
    let profiles = s.profiles();
    assert_eq!(profiles.len(), 1, "{profiles:#?}");
    assert!(profiles[0].area() > 0.0);
    // Pieces start and end on the line.
    for c in &profiles[0].outer.curves {
        for t in [c.start, c.end] {
            assert!(s.curve_point(c.entity, t).unwrap().y.abs() < 1e-7);
        }
    }
}

#[test]
fn profile_curves_chain_end_to_end() {
    let mut s = Sketch::default();
    s.add_rectangle(p(0.0, 0.0), p(10.0, 5.0));
    s.add_circle(p(10.0, 2.5), 1.0);
    for profile in s.profiles() {
        for l in std::iter::once(&profile.outer).chain(&profile.holes) {
            let n = l.curves.len();
            for k in 0..n {
                let (a, b) = (&l.curves[k], &l.curves[(k + 1) % n]);
                let end = s.curve_point(a.entity, a.end).unwrap();
                let start = s.curve_point(b.entity, b.start).unwrap();
                assert!((end - start).norm() < 1e-7, "{a:?} -> {b:?}");
            }
        }
    }
}

#[test]
fn shared_and_overlapping_edges_are_merged() {
    // Two rectangles sharing a side.
    let mut s = Sketch::default();
    s.add_rectangle(p(0.0, 0.0), p(1.0, 1.0));
    s.add_rectangle(p(1.0, 0.0), p(2.0, 1.0));
    let areas: Vec<f64> = sorted(s.profiles()).iter().map(Profile::area).collect();
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(areas.iter().all(|&a| close(a, 1.0, 1e-12)));

    // An L: a square on top of the left half of a 2 × 1 rectangle.
    let mut s = Sketch::default();
    s.add_rectangle(p(0.0, 0.0), p(2.0, 1.0));
    s.add_rectangle(p(0.0, 1.0), p(1.0, 2.0));
    let areas: Vec<f64> = sorted(s.profiles()).iter().map(Profile::area).collect();
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(close(areas[0], 1.0, 1e-12) && close(areas[1], 2.0, 1e-12));

    // A small square in the corner of a big one.
    let mut s = Sketch::default();
    s.add_rectangle(p(0.0, 0.0), p(4.0, 4.0));
    s.add_rectangle(p(0.0, 0.0), p(1.0, 1.0));
    let areas: Vec<f64> = sorted(s.profiles()).iter().map(Profile::area).collect();
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(close(areas[0], 1.0, 1e-12) && close(areas[1], 15.0, 1e-12));

    // A line drawn along the top of a rectangle and past both ends, plus a divider.
    let mut s = Sketch::default();
    s.add_rectangle(p(0.0, 0.0), p(4.0, 2.0));
    s.add_line_between(p(-1.0, 2.0), p(5.0, 2.0));
    assert_eq!(s.profiles().len(), 1);
    s.add_line_between(p(1.0, 0.0), p(1.0, 2.0));
    let areas: Vec<f64> = sorted(s.profiles()).iter().map(Profile::area).collect();
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(close(areas[0], 2.0, 1e-12) && close(areas[1], 6.0, 1e-12));

    // The same circle drawn twice.
    let mut s = Sketch::default();
    s.add_circle(p(0.0, 0.0), 1.0);
    s.add_circle(p(0.0, 0.0), 1.0);
    assert_eq!(s.profiles().len(), 1);
}

#[test]
fn small_holes_in_large_plates_are_kept() {
    let mut s = Sketch::default();
    s.add_rectangle(p(0.0, 0.0), p(10_000.0, 10_000.0));
    s.add_circle(p(5_000.0, 5_000.0), 0.5);
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 2);
    assert!(close(profiles[0].area(), PI * 0.25, 1e-3));
    assert_eq!(profiles[1].holes.len(), 1);
}

#[test]
fn ellipse_tangent_to_lines_splits_regions() {
    // A rotated ellipse inscribed in its bounding box touches all four sides.
    let (a, b, rot) = (3.0f64, 1.0f64, 0.5f64);
    let hx = ((a * rot.cos()).powi(2) + (b * rot.sin()).powi(2)).sqrt();
    let hy = ((a * rot.sin()).powi(2) + (b * rot.cos()).powi(2)).sqrt();
    let mut s = Sketch::default();
    s.add_rectangle(p(-hx, -hy), p(hx, hy));
    s.add_ellipse(p(0.0, 0.0), a, b, rot);
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 5, "{profiles:#?}");
    let total: f64 = profiles.iter().map(Profile::area).sum();
    assert!(close(total, 4.0 * hx * hy, 1e-3));
    assert!(close(profiles[4].area(), PI * a * b, 1e-3));
    assert!(profiles.iter().all(|p| p.holes.is_empty()));
}

#[test]
fn round_ellipse_tangent_inside_a_wedge() {
    let (d, half) = (4.0f64, PI / 6.0);
    let r = d * half.sin();
    let tip = p(0.0, 0.0);
    let (top, bottom) = (p(8.0, 8.0 * half.tan()), p(8.0, -8.0 * half.tan()));
    let mut s = Sketch::default();
    s.add_polyline(&[tip, top, bottom], true);
    s.add_ellipse(p(d, 0.0), r, r, 0.3);
    let profiles = sorted(s.profiles());
    assert_eq!(profiles.len(), 3, "{profiles:#?}");
    let triangle = 8.0 * 8.0 * half.tan();
    let total: f64 = profiles.iter().map(Profile::area).sum();
    assert!(close(total, triangle, 1e-3));
}
