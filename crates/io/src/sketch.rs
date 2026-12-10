//! Sketches to and from 2D drawings: Fusion's Insert DXF and Save As DXF.
//!
//! [`insert_drawing`] adds a [`Drawing2d`] (from [`dxf::read_dxf`](crate::dxf::read_dxf)
//! or any other 2D source) to a [`Sketch`]; [`sketch_to_drawing`] goes the other way for
//! [`dxf::write_dxf`](crate::dxf::write_dxf). [`insert_dxf`] and [`write_sketch_dxf`]
//! wrap the two with the DXF reader and writer.
//!
//! # Insert
//!
//! - Lines, circles, arcs and full ellipses become the same sketch entities. Polylines
//!   become lines and arcs (bulges), sharing their vertices.
//! - Curve ends closer than [`InsertOptions::merge_tolerance`] become one point entity, so
//!   imported outlines are connected the way a drawn sketch is and form profiles.
//! - Splines that are already clamped, uniform and non-rational (what the sketch itself
//!   writes) come in exactly. Other splines (non-uniform knots, weights, fit points only,
//!   closed) and elliptical arcs are sampled and fitted with
//!   [`fit_spline`](c360_sketch::fit_spline) within [`InsertOptions::fit_tolerance`]; the
//!   report counts them.
//! - Inserted geometry is unconstrained, as in Fusion.
//!
//! # Export
//!
//! Every non-construction curve is written in sketch-plane coordinates (millimetres) on
//! layer `0`; construction curves are left out unless
//! [`DrawingOptions::construction_layer`] names a layer for them. Splines are written with
//! their clamped uniform knot vector; points are not written.

use std::io::{BufRead, Write};

use c360_core_math::{Interval, Point2, Vector2};
use c360_geometry::Curve2;
use c360_sketch::{BSpline2, EntityId, EntityKind, Sketch, SketchCurve, fit_spline};

use crate::drawing::{Curve2d, Entity2d, PolyVertex, Spline2d};
use crate::{Drawing2d, ImportOptions, IoError, LengthUnit};

const TAU: f64 = std::f64::consts::TAU;

/// How [`insert_drawing`] places and joins geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct InsertOptions {
    /// Added to every drawing coordinate (Fusion's insert point).
    pub offset: Vector2,
    /// Uniform scale applied before the offset.
    pub scale: f64,
    /// Curve ends closer than this (mm) share one point entity.
    pub merge_tolerance: f64,
    /// Largest deviation (mm) allowed when a curve is approximated by a spline.
    pub fit_tolerance: f64,
    /// Only insert entities on these layers (case-insensitive); empty inserts every layer.
    pub layers: Vec<String>,
}

impl Default for InsertOptions {
    fn default() -> Self {
        Self {
            offset: Vector2::zeros(),
            scale: 1.0,
            merge_tolerance: 1e-6,
            fit_tolerance: 1e-4,
            layers: Vec::new(),
        }
    }
}

/// What [`insert_drawing`] did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InsertReport {
    /// The sketch entities created (points and curves), in creation order.
    pub created: Vec<EntityId>,
    /// Drawing entities approximated by a fitted spline.
    pub approximated: usize,
    /// Drawing entities skipped (degenerate, or on a layer not asked for), with why.
    pub skipped: Vec<String>,
}

/// Add the drawing's curves to `sketch`.
pub fn insert_drawing(
    sketch: &mut Sketch,
    drawing: &Drawing2d,
    options: &InsertOptions,
) -> InsertReport {
    let mut ins = Inserter {
        sketch,
        options,
        report: InsertReport::default(),
        ends: Vec::new(),
    };
    for (i, e) in drawing.entities.iter().enumerate() {
        if !options.layers.is_empty()
            && !options
                .layers
                .iter()
                .any(|l| l.eq_ignore_ascii_case(&e.layer))
        {
            ins.report
                .skipped
                .push(format!("entity {i}: layer {:?} not selected", e.layer));
            continue;
        }
        if let Err(why) = ins.curve(&e.curve) {
            ins.report.skipped.push(format!("entity {i}: {why}"));
        }
    }
    ins.report
}

/// Read an ASCII DXF and insert it into `sketch` (units converted to millimetres).
pub fn insert_dxf<R: BufRead>(
    sketch: &mut Sketch,
    input: R,
    import: &ImportOptions,
    options: &InsertOptions,
) -> Result<InsertReport, IoError> {
    let doc = crate::dxf::read_dxf(input, import)?;
    let mut report = InsertReport::default();
    for w in &doc.warnings {
        report.skipped.push(w.clone());
    }
    for d in &doc.drawings {
        let r = insert_drawing(sketch, d, options);
        report.created.extend(r.created);
        report.approximated += r.approximated;
        report.skipped.extend(r.skipped);
    }
    Ok(report)
}

struct Inserter<'a> {
    sketch: &'a mut Sketch,
    options: &'a InsertOptions,
    report: InsertReport,
    /// Curve end points created so far, for merging.
    ends: Vec<(Point2, EntityId)>,
}

impl Inserter<'_> {
    fn map(&self, p: Point2) -> Point2 {
        Point2::from(p.coords * self.options.scale + self.options.offset)
    }

    fn size(&self, d: f64) -> f64 {
        d * self.options.scale.abs()
    }

    fn point(&mut self, p: Point2) -> EntityId {
        let id = self.sketch.add_point(p);
        self.report.created.push(id);
        id
    }

    /// A curve end: an existing end point within the merge tolerance, or a new one.
    fn end(&mut self, p: Point2) -> EntityId {
        let tol = self.options.merge_tolerance;
        if let Some((_, id)) = self.ends.iter().find(|(q, _)| (q - p).norm() <= tol) {
            return *id;
        }
        let id = self.point(p);
        self.ends.push((p, id));
        id
    }

    fn add(&mut self, kind: EntityKind) {
        let id = self
            .sketch
            .add_entity(c360_sketch::Entity::new(kind))
            .expect("inserted curves reference inserted points");
        self.report.created.push(id);
    }

    fn line(&mut self, a: Point2, b: Point2) -> Result<(), &'static str> {
        if (a - b).norm() <= self.options.merge_tolerance {
            return Err("zero-length line");
        }
        let (s, e) = (self.end(a), self.end(b));
        if s == e {
            return Err("zero-length line");
        }
        self.add(EntityKind::Line { start: s, end: e });
        Ok(())
    }

    /// A counter-clockwise arc (already mapped coordinates).
    fn arc(&mut self, c: Point2, a: Point2, b: Point2) {
        let center = self.point(c);
        let (s, e) = (self.end(a), self.end(b));
        self.add(EntityKind::Arc {
            center,
            start: s,
            end: e,
        });
    }

    fn fitted(&mut self, pts: &[Point2]) -> Result<(), &'static str> {
        let s = fit_spline(pts, self.options.fit_tolerance).ok_or("degenerate curve")?;
        self.report.approximated += 1;
        self.spline(&s);
        Ok(())
    }

    fn spline(&mut self, s: &BSpline2) {
        let n = s.control_points.len();
        let ctrl: Vec<EntityId> = s
            .control_points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                if i == 0 || i + 1 == n {
                    self.end(*p)
                } else {
                    self.point(*p)
                }
            })
            .collect();
        self.add(EntityKind::Spline {
            control_points: ctrl,
            degree: s.degree,
        });
    }

    fn curve(&mut self, c: &Curve2d) -> Result<(), &'static str> {
        match c {
            Curve2d::Line { start, end } => self.line(self.map(*start), self.map(*end)),
            Curve2d::Circle { center, radius } => {
                let r = self.size(*radius);
                if !(r > 0.0 && r.is_finite()) {
                    return Err("circle with no radius");
                }
                let c = self.point(self.map(*center));
                self.add(EntityKind::Circle {
                    center: c,
                    radius: r,
                });
                Ok(())
            }
            Curve2d::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                if !(*radius > 0.0 && radius.is_finite()) {
                    return Err("arc with no radius");
                }
                let at = |t: f64| center + Vector2::new(t.cos(), t.sin()) * *radius;
                let (a, b) = (self.map(at(*start_angle)), self.map(at(*end_angle)));
                // A negative scale is a point reflection in 2D: orientation is kept.
                let c = self.map(*center);
                self.arc(c, a, b);
                Ok(())
            }
            Curve2d::Ellipse {
                center,
                major_axis,
                ratio,
                start_param,
                end_param,
            } => {
                let a = major_axis.coords.norm();
                if !(a > 0.0 && *ratio > 0.0 && a.is_finite()) {
                    return Err("degenerate ellipse");
                }
                let u = major_axis.coords / a;
                let v = Vector2::new(-u.y, u.x);
                let b = a * ratio;
                let span = end_param - start_param;
                let full = span.rem_euclid(TAU) < 1e-9 || span.abs() >= TAU - 1e-9;
                if full {
                    let c = self.point(self.map(*center));
                    let m = major_axis.coords * self.options.scale;
                    self.add(EntityKind::Ellipse {
                        center: c,
                        major_radius: self.size(a),
                        minor_radius: self.size(b),
                        rotation: m.y.atan2(m.x),
                    });
                    return Ok(());
                }
                let t1 = start_param + span.rem_euclid(TAU);
                let pts: Vec<Point2> = Interval::new(*start_param, t1)
                    .samples(256)
                    .map(|t| self.map(center + u * (a * t.cos()) + v * (b * t.sin())))
                    .collect();
                self.fitted(&pts)
            }
            Curve2d::Polyline { vertices, closed } => {
                let n = vertices.len();
                if n < 2 {
                    return Err("polyline with fewer than two vertices");
                }
                let segs = if *closed { n } else { n - 1 };
                let mut any = false;
                for i in 0..segs {
                    let (v0, v1) = (vertices[i], vertices[(i + 1) % n]);
                    any |= self.bulge_segment(v0, v1.point).is_ok();
                }
                if any {
                    Ok(())
                } else {
                    Err("polyline with no length")
                }
            }
            Curve2d::Spline(s) => self.dxf_spline(s),
        }
    }

    fn bulge_segment(&mut self, v0: PolyVertex, p1: Point2) -> Result<(), &'static str> {
        let (p0, b) = (v0.point, v0.bulge);
        if b.abs() < 1e-12 || !b.is_finite() {
            return self.line(self.map(p0), self.map(p1));
        }
        let chord = p1 - p0;
        if chord.norm() == 0.0 {
            return Err("zero-length arc segment");
        }
        let mid = p0 + chord / 2.0;
        let c = mid + Vector2::new(-chord.y, chord.x) * ((1.0 - b * b) / (4.0 * b));
        let (a, e) = if b > 0.0 { (p0, p1) } else { (p1, p0) };
        self.arc(self.map(c), self.map(a), self.map(e));
        Ok(())
    }

    fn dxf_spline(&mut self, s: &Spline2d) -> Result<(), &'static str> {
        let n = s.control_points.len();
        if n >= 2 && !s.closed && exact_sketch_spline(s) {
            let ctrl: Vec<Point2> = s.control_points.iter().map(|p| self.map(*p)).collect();
            let sp = BSpline2::new(s.degree, ctrl).ok_or("spline needs two control points")?;
            self.spline(&sp);
            return Ok(());
        }
        if n >= 2 && s.knots.len() == n + s.degree as usize + 1 {
            let pts: Vec<Point2> = nurbs_samples(s, 64 * n.max(4))
                .ok_or("invalid spline knots or weights")?
                .into_iter()
                .map(|p| self.map(p))
                .collect();
            return self.fitted(&pts);
        }
        if s.fit_points.len() >= 2 {
            let pts: Vec<Point2> = s.fit_points.iter().map(|p| self.map(*p)).collect();
            return self.fitted(&pts);
        }
        Err("spline without usable control or fit points")
    }
}

/// Whether a DXF spline is exactly the sketch's clamped uniform non-rational kind.
fn exact_sketch_spline(s: &Spline2d) -> bool {
    let n = s.control_points.len();
    let p = s.degree as usize;
    if p == 0 || p >= n {
        return false;
    }
    if !s.weights.is_empty() && s.weights.iter().any(|w| (w - s.weights[0]).abs() > 1e-12) {
        return false;
    }
    if s.knots.len() != n + p + 1 {
        return false;
    }
    let (k0, k1) = (s.knots[0], s.knots[s.knots.len() - 1]);
    if k1 <= k0 {
        return false;
    }
    let spans = (n - p) as f64;
    s.knots.iter().enumerate().all(|(i, k)| {
        let want = if i <= p {
            0.0
        } else if i >= n {
            1.0
        } else {
            (i - p) as f64 / spans
        };
        ((k - k0) / (k1 - k0) - want).abs() < 1e-9
    })
}

/// Points along a (possibly rational, non-uniform) B-spline, evenly spaced in parameter.
fn nurbs_samples(s: &Spline2d, count: usize) -> Option<Vec<Point2>> {
    let n = s.control_points.len();
    let p = s.degree as usize;
    let k = &s.knots;
    if p == 0 || k.windows(2).any(|w| w[1] < w[0]) {
        return None;
    }
    let w = |i: usize| {
        if s.weights.len() == n {
            s.weights[i]
        } else {
            1.0
        }
    };
    if (0..n).any(|i| !(w(i) > 0.0 && w(i).is_finite())) {
        return None;
    }
    let (u0, u1) = (k[p], k[n]);
    if u1 <= u0 {
        return None;
    }
    let mut out = Vec::with_capacity(count + 1);
    for j in 0..=count {
        let u = u0 + (u1 - u0) * j as f64 / count as f64;
        // Span with k[span] <= u < k[span+1], clamped to the last non-empty one.
        let mut span = p;
        while span + 1 < n && k[span + 1] <= u {
            span += 1;
        }
        let mut d: Vec<[f64; 3]> = (0..=p)
            .map(|j| {
                let i = j + span - p;
                let q = s.control_points[i];
                [q.x * w(i), q.y * w(i), w(i)]
            })
            .collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let lo = k[j + span - p];
                let hi = k[j + 1 + span - r];
                let a = if hi > lo { (u - lo) / (hi - lo) } else { 0.0 };
                let prev = d[j - 1];
                for (v, q) in d[j].iter_mut().zip(prev) {
                    *v = (1.0 - a) * q + a * *v;
                }
            }
        }
        let [x, y, ww] = d[p];
        out.push(Point2::new(x / ww, y / ww));
    }
    Some(out)
}

/// How [`sketch_to_drawing`] writes a sketch.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrawingOptions {
    /// Layer for construction curves; `None` leaves them out (Fusion's default).
    pub construction_layer: Option<String>,
}

/// The sketch's curves as a drawing, in sketch-plane millimetres.
pub fn sketch_to_drawing(sketch: &Sketch, name: &str, options: &DrawingOptions) -> Drawing2d {
    let mut entities = Vec::new();
    for (id, e) in sketch.entities() {
        if !e.kind.is_curve() {
            continue;
        }
        let layer = if e.construction {
            match &options.construction_layer {
                Some(l) => l.clone(),
                None => continue,
            }
        } else {
            "0".to_owned()
        };
        let Some(curve) = sketch.curve(id) else {
            continue;
        };
        let curve = match curve {
            SketchCurve::Line(l) => {
                let (a, b) = (l.point_at(0.0), l.point_at(1.0));
                // A line degenerated to a point is not worth writing.
                if a == b {
                    continue;
                }
                Curve2d::Line { start: a, end: b }
            }
            SketchCurve::Circle(c) => Curve2d::Circle {
                center: c.center,
                radius: c.radius,
            },
            SketchCurve::Arc(a) => Curve2d::Arc {
                center: a.basis.center,
                radius: a.basis.radius,
                start_angle: a.range.min.rem_euclid(TAU),
                end_angle: a.range.max.rem_euclid(TAU),
            },
            SketchCurve::Ellipse(el) => {
                let axis = el.major_axis.into_inner() * el.major_radius;
                Curve2d::Ellipse {
                    center: el.center,
                    major_axis: Point2::from(axis),
                    ratio: el.minor_radius / el.major_radius,
                    start_param: 0.0,
                    end_param: TAU,
                }
            }
            SketchCurve::Spline(s) => Curve2d::Spline(Spline2d {
                degree: s.effective_degree() as u32,
                knots: s.knots(),
                control_points: s.control_points.clone(),
                weights: Vec::new(),
                fit_points: Vec::new(),
                closed: false,
            }),
        };
        entities.push(Entity2d { layer, curve });
    }
    Drawing2d {
        name: name.to_owned(),
        entities,
    }
}

/// Write the sketch as an AutoCAD 2000 DXF (Fusion's Save As DXF), coordinates in `unit`.
pub fn write_sketch_dxf(
    sketch: &Sketch,
    sink: &mut dyn Write,
    unit: LengthUnit,
    options: &DrawingOptions,
) -> Result<(), IoError> {
    let drawing = sketch_to_drawing(sketch, "sketch", options);
    crate::dxf::write_dxf(&[drawing], sink, unit)
}
