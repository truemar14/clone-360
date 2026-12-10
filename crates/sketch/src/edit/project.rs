//! Project and include: bring 3D geometry (model edges, points, other sketches' curves)
//! onto the sketch plane.

use c360_core_math::{Interval, Point2, Point3, Vector2};
use c360_geometry::{Circle3, Curve3, Ellipse3};

use super::{EditError, EditResult};
use crate::entity::{Entity, EntityKind};
use crate::fit::fit_spline;
use crate::sketch::Sketch;

const TAU: f64 = std::f64::consts::TAU;

/// 3D geometry to project onto the sketch plane.
///
/// The kernel hands a body edge over as its carrier curve plus parameter range; exact
/// carriers (lines, circles, ellipses) project to exact sketch geometry where the sketch
/// can hold it, everything else becomes a fitted spline.
#[derive(Debug, Clone, Copy)]
pub enum Projectable<'a> {
    /// A vertex or sketch point.
    Point(Point3),
    /// A straight edge.
    Segment {
        /// Start.
        start: Point3,
        /// End.
        end: Point3,
    },
    /// A circular edge over a parameter range (`[0, 2π]` for a full circle).
    Circle {
        /// The carrier circle.
        circle: &'a Circle3,
        /// The edge's parameter range on it.
        range: Interval,
    },
    /// An elliptical edge over a parameter range.
    Ellipse {
        /// The carrier ellipse.
        ellipse: &'a Ellipse3,
        /// The edge's parameter range on it.
        range: Interval,
    },
    /// Any other curve over a parameter range.
    Curve {
        /// The carrier curve.
        curve: &'a dyn Curve3,
        /// The edge's parameter range on it.
        range: Interval,
    },
}

impl Sketch {
    /// Project 3D geometry orthogonally onto the sketch plane (Fusion's Project / Include).
    ///
    /// The result is fixed sketch geometry: a point, a line, a circle or arc (a circle in a
    /// plane parallel to the sketch), an ellipse (a full circle or ellipse at an angle), a
    /// line (a circle or ellipse seen edge-on), or a spline fitted within 1e-5 of the
    /// curve's size. Keeping projections associative (re-projecting when the edge changes)
    /// is the model's job; it can replace the returned entities on regeneration.
    pub fn project(&mut self, geometry: &Projectable<'_>) -> Result<EditResult, EditError> {
        let mut result = EditResult::default();
        let to2 = |p: &Point3| self.plane.to_sketch(p);
        match *geometry {
            Projectable::Point(p) => {
                let id = self.add_fixed_point(to2(&p));
                result.created.push(id);
            }
            Projectable::Segment { start, end } => {
                self.add_projected_polyline(&[to2(&start), to2(&end)], &mut result);
            }
            Projectable::Circle { circle, range } => {
                let f = &circle.frame;
                let r = circle.radius;
                self.project_conic(
                    f.origin,
                    f.x.into_inner() * r,
                    f.y.into_inner() * r,
                    range,
                    &mut result,
                )?;
            }
            Projectable::Ellipse { ellipse, range } => {
                let f = &ellipse.frame;
                self.project_conic(
                    f.origin,
                    f.x.into_inner() * ellipse.major_radius,
                    f.y.into_inner() * ellipse.minor_radius,
                    range,
                    &mut result,
                )?;
            }
            Projectable::Curve { curve, range } => {
                let range = if range.is_finite() {
                    range
                } else {
                    curve.domain()
                };
                if !range.is_finite() || range.is_empty() {
                    return Err(EditError::InvalidInput(
                        "projected curve needs a finite range",
                    ));
                }
                let n = (curve.sample_hint() * 16).clamp(64, 1024);
                let pts: Vec<Point2> = range.samples(n).map(|t| to2(&curve.point_at(t))).collect();
                self.add_projected_samples(&pts, &mut result);
            }
        }
        Ok(result)
    }

    /// Project `c + cos t·x + sin t·y` (a circle or ellipse in 3D) over `range`.
    fn project_conic(
        &mut self,
        c: Point3,
        x: c360_core_math::Vector3,
        y: c360_core_math::Vector3,
        range: Interval,
        result: &mut EditResult,
    ) -> Result<(), EditError> {
        if range.is_empty() || !range.is_finite() {
            return Err(EditError::InvalidInput(
                "projected curve needs a finite range",
            ));
        }
        let plane = self.plane;
        let c2 = plane.to_sketch(&c);
        let v =
            |w: &c360_core_math::Vector3| Vector2::new(w.dot(&plane.x_axis), w.dot(&plane.y_axis));
        let (x2, y2) = (v(&x), v(&y));
        let at = |t: f64| {
            let (s, co) = t.sin_cos();
            c2 + x2 * co + y2 * s
        };
        let size = x.norm().max(y.norm());
        let full = range.length() >= TAU - 1e-12;
        let cross = x2.perp(&y2);
        // Seen edge-on: the projection is a segment along the longer projected axis.
        if cross.abs() <= 1e-9 * size * size {
            let dir = if x2.norm() >= y2.norm() { x2 } else { y2 };
            let n = dir.norm();
            if n <= 1e-12 * size.max(1.0) {
                let id = self.add_fixed_point(c2);
                result.created.push(id);
                return Ok(());
            }
            let u = dir / n;
            let f = |t: f64| (at(t) - c2).dot(&u);
            let t0 = (y2.dot(&u)).atan2(x2.dot(&u));
            let mut cands = vec![range.min, range.max];
            for k in -3..=3 {
                let t = t0 + k as f64 * std::f64::consts::PI;
                if range.contains(t) {
                    cands.push(t);
                }
            }
            let lo = cands
                .iter()
                .copied()
                .fold(f64::INFINITY, |a, t| a.min(f(t)));
            let hi = cands
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, |a, t| a.max(f(t)));
            self.add_projected_polyline(&[c2 + u * lo, c2 + u * hi], result);
            return Ok(());
        }
        let circular =
            (x2.norm() - y2.norm()).abs() <= 1e-9 * size && x2.dot(&y2).abs() <= 1e-9 * size * size;
        if circular {
            let r = x2.norm();
            if full {
                let center = self.add_fixed_point(c2);
                let circle = self.add_fixed(EntityKind::Circle { center, radius: r });
                result.created.extend([center, circle]);
            } else {
                // Counter-clockwise in the sketch when the circle's normal faces the same way.
                let (a, b) = if cross > 0.0 {
                    (at(range.min), at(range.max))
                } else {
                    (at(range.max), at(range.min))
                };
                let center = self.add_fixed_point(c2);
                let start = self.add_fixed_point(a);
                let end = self.add_fixed_point(b);
                let arc = self.add_fixed(EntityKind::Arc { center, start, end });
                result.created.extend([center, start, end, arc]);
            }
            return Ok(());
        }
        if full {
            // Principal axes of the conjugate semi-diameters x2, y2.
            let m = c360_core_math::Matrix2::new(x2.x, y2.x, x2.y, y2.y);
            let svd = m.svd(true, false);
            let u = svd.u.expect("requested");
            let (s0, s1) = (svd.singular_values[0], svd.singular_values[1]);
            let (major, minor, axis) = if s0 >= s1 {
                (s0, s1, u.column(0).into_owned())
            } else {
                (s1, s0, u.column(1).into_owned())
            };
            let center = self.add_fixed_point(c2);
            let e = self.add_fixed(EntityKind::Ellipse {
                center,
                major_radius: major,
                minor_radius: minor,
                rotation: axis.y.atan2(axis.x),
            });
            result.created.extend([center, e]);
            return Ok(());
        }
        // An elliptical arc: the sketch has no elliptical arcs, so fit a spline.
        let n = 256;
        let pts: Vec<Point2> = range.samples(n).map(at).collect();
        self.add_projected_samples(&pts, result);
        Ok(())
    }

    fn add_fixed(&mut self, kind: EntityKind) -> crate::EntityId {
        self.add_entity(Entity {
            kind,
            construction: false,
            fixed: true,
        })
        .expect("projection references its own points")
    }

    fn add_fixed_point(&mut self, p: Point2) -> crate::EntityId {
        self.add_fixed(EntityKind::Point { position: p })
    }

    /// A projected segment, or a point if it collapsed.
    fn add_projected_polyline(&mut self, pts: &[Point2; 2], result: &mut EditResult) {
        let tol = self.edit_tol();
        if (pts[1] - pts[0]).norm() <= tol {
            let id = self.add_fixed_point(pts[0]);
            result.created.push(id);
            return;
        }
        let a = self.add_fixed_point(pts[0]);
        let b = self.add_fixed_point(pts[1]);
        let l = self.add_fixed(EntityKind::Line { start: a, end: b });
        result.created.extend([a, b, l]);
    }

    /// Projected samples of a free-form curve: a point, a line, or a fitted spline.
    fn add_projected_samples(&mut self, pts: &[Point2], result: &mut EditResult) {
        let (first, last) = (pts[0], *pts.last().expect("samples"));
        let size = pts.iter().map(|p| (p - first).norm()).fold(0.0, f64::max);
        let tol = (1e-5 * size).max(1e-9);
        if size <= self.edit_tol() {
            let id = self.add_fixed_point(first);
            result.created.push(id);
            return;
        }
        let chord = last - first;
        if chord.norm() > tol {
            let n = Vector2::new(-chord.y, chord.x) / chord.norm();
            let straight = pts.iter().all(|p| (p - first).dot(&n).abs() <= tol)
                && pts.iter().all(|p| {
                    let s = (p - first).dot(&chord) / chord.norm_squared();
                    (-1e-9..=1.0 + 1e-9).contains(&s)
                });
            if straight {
                self.add_projected_polyline(&[first, last], result);
                return;
            }
        }
        let spline = fit_spline(pts, tol).expect("at least two samples");
        let ids: Vec<_> = spline
            .control_points
            .iter()
            .map(|p| self.add_fixed_point(*p))
            .collect();
        result.created.extend(ids.iter().copied());
        let s = self.add_fixed(EntityKind::Spline {
            control_points: ids,
            degree: spline.degree,
        });
        result.created.push(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::SketchCurve;
    use crate::edit::assert_close;
    use crate::sketch::SketchPlane;
    use c360_core_math::{Frame3, Vector3};
    use c360_geometry::{Curve2, Line3};

    fn kinds(s: &Sketch, r: &EditResult) -> Vec<&'static str> {
        r.created_curves(s)
            .map(|id| s.entity(id).unwrap().kind.name())
            .collect()
    }

    #[test]
    fn project_segment_and_point_onto_offset_plane() {
        let plane = SketchPlane::new(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
        )
        .unwrap();
        let mut s = Sketch::new(plane);
        let r = s
            .project(&Projectable::Segment {
                start: Point3::new(0.0, 0.0, 0.0),
                end: Point3::new(-2.0, 3.0, 9.0),
            })
            .unwrap();
        assert_eq!(kinds(&s, &r), ["line"]);
        let (a, b) = s.curve(r.created[2]).unwrap().end_points().unwrap();
        assert_close(a, Point2::new(0.0, 0.0));
        assert_close(b, Point2::new(3.0, 2.0));
        assert!(s.entity(r.created[2]).unwrap().fixed);
        // A segment along the view direction collapses to a point.
        let r = s
            .project(&Projectable::Segment {
                start: Point3::new(1.0, 1.0, 0.0),
                end: Point3::new(1.0, 1.0, 3.0),
            })
            .unwrap();
        assert_eq!(r.created.len(), 1);
        assert!(s.entity(r.created[0]).unwrap().kind.is_point());
    }

    #[test]
    fn project_circles_parallel_tilted_and_edge_on() {
        let mut s = Sketch::default();
        let flat = Circle3::new(
            Frame3::from_normal(Point3::new(1.0, 2.0, 7.0), Vector3::z()).unwrap(),
            3.0,
        )
        .unwrap();
        let r = s
            .project(&Projectable::Circle {
                circle: &flat,
                range: Interval::new(0.0, TAU),
            })
            .unwrap();
        assert_eq!(kinds(&s, &r), ["circle"]);

        // A quarter arc of a circle facing down projects to a clockwise arc, stored
        // counter-clockwise with swapped ends.
        let down = Circle3::new(
            Frame3::new(Point3::origin(), -Vector3::z(), Vector3::x()).unwrap(),
            2.0,
        )
        .unwrap();
        let r = s
            .project(&Projectable::Circle {
                circle: &down,
                range: Interval::new(0.0, std::f64::consts::FRAC_PI_2),
            })
            .unwrap();
        assert_eq!(kinds(&s, &r), ["arc"]);
        let arc = s.curve(*r.created.last().unwrap()).unwrap();
        assert_close(
            arc.point_at(arc.domain().mid()),
            Point2::new(2f64.sqrt(), -(2f64.sqrt())),
        );

        // Tilted 60°: an ellipse with semi-axes 2 and 1.
        let tilt = Circle3::new(
            Frame3::new(
                Point3::origin(),
                Vector3::new(0.0, (60f64).to_radians().sin(), (60f64).to_radians().cos()),
                Vector3::x(),
            )
            .unwrap(),
            2.0,
        )
        .unwrap();
        let r = s
            .project(&Projectable::Circle {
                circle: &tilt,
                range: Interval::new(0.0, TAU),
            })
            .unwrap();
        assert_eq!(kinds(&s, &r), ["ellipse"]);
        let SketchCurve::Ellipse(e) = s.curve(*r.created.last().unwrap()).unwrap() else {
            panic!()
        };
        assert!((e.major_radius - 2.0).abs() < 1e-9 && (e.minor_radius - 1.0).abs() < 1e-9);
        assert!(e.major_axis.x.abs() > 1.0 - 1e-9);

        // Half of it: a fitted spline that stays on the ellipse.
        let r = s
            .project(&Projectable::Circle {
                circle: &tilt,
                range: Interval::new(0.0, std::f64::consts::PI),
            })
            .unwrap();
        assert_eq!(kinds(&s, &r), ["spline"]);
        let sp = s.curve(*r.created.last().unwrap()).unwrap();
        for i in 0..=20 {
            let p = sp.point_at(i as f64 / 20.0);
            let implicit = (p.x / 2.0).powi(2) + (p.y / 1.0).powi(2);
            assert!((implicit - 1.0).abs() < 1e-4, "{p:?}");
        }

        // Edge-on: a segment across the diameter.
        let side = Circle3::new(
            Frame3::new(Point3::origin(), Vector3::y(), Vector3::x()).unwrap(),
            2.0,
        )
        .unwrap();
        let r = s
            .project(&Projectable::Circle {
                circle: &side,
                range: Interval::new(0.0, TAU),
            })
            .unwrap();
        assert_eq!(kinds(&s, &r), ["line"]);
        let (a, b) = s
            .curve(*r.created.last().unwrap())
            .unwrap()
            .end_points()
            .unwrap();
        assert!(((a - b).norm() - 4.0).abs() < 1e-9);
    }

    #[test]
    fn project_generic_curve_as_line_or_spline() {
        let mut s = Sketch::default();
        let l = Line3::new(Point3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 1.0, 1.0)).unwrap();
        let r = s
            .project(&Projectable::Curve {
                curve: &l,
                range: Interval::new(0.0, 2.0),
            })
            .unwrap();
        assert_eq!(kinds(&s, &r), ["line"]);
    }
}
