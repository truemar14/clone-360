//! Sweep, loft, hole, pattern, mirror and thread features.
//!
//! Every feature here makes tool solids and hands them to [`Regen::combine`] like
//! extrude and revolve do. `combine` remembers each feature's tools, so a pattern or
//! mirror of features re-applies them at the new places with the feature's own
//! operation (a patterned hole cuts, a patterned boss joins).

use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use c360_core_math::nalgebra::{Isometry3, Translation3, UnitQuaternion};
use c360_core_math::{Frame3, Point2, Point3, Similarity3, UnitVector3, Vector2, Vector3};
use c360_geometry::{Circle2, Circle3, Curve3, NurbsCurve3};
use c360_kernel::{
    Axis, Extent, PathSegment, Profile as KernelProfile, ProfileCurve, ProfileSegment, Region,
    SweepOrientation as KernelOrientation, SweepPath,
};
use c360_sketch::EntityKind;
use c360_topology::EntityRef;

use super::names::{self, Named};
use super::{Outcome, Regen, corners, kernel_message};
use crate::feature::{
    BodyOperation, CircularPatternFeature, ExtentTarget, HoleExtent, HoleFeature, HoleKind,
    LoftFeature, MirrorFeature, PatternDirection, PatternTarget, RectangularPatternFeature,
    SketchCurveRef, SweepFeature, SweepOrientation, ThreadFeature, ThreadSpec,
};
use crate::ids::{BodyId, ComponentId, FeatureId};
use crate::naming::{FaceKey, FaceRole, GeneratedRole, PlaneRef};

/// The tool solids a feature combined with the bodies, kept for patterns and mirrors.
#[derive(Debug, Clone)]
pub(super) struct Recorded {
    /// How they were combined.
    pub op: BodyOperation,
    /// The bodies they were combined with (empty: the whole component).
    pub targets: Vec<BodyId>,
    /// The tools, in model space, with their face names.
    pub solids: Vec<Named>,
}

/// Where a pattern or mirror puts a copy.
#[derive(Debug, Clone, Copy)]
enum Placement {
    /// A rigid motion.
    Rigid(Similarity3),
    /// A reflection in the XY plane of a frame.
    Mirror(Frame3),
}

/// The most copies a pattern makes, so a typo cannot hang the app.
const MAX_INSTANCES: usize = 2_000;

/// A sketch curve of a sweep path, before it is chained.
#[derive(Debug, Clone)]
enum PathPiece {
    Line(Point3, Point3),
    Arc {
        circle: Circle3,
        start: f64,
        sweep: f64,
    },
    /// Sample points of an ellipse or spline, in curve order.
    Samples(Vec<Point3>),
}

impl PathPiece {
    fn ends(&self) -> (Point3, Point3) {
        match self {
            Self::Line(a, b) => (*a, *b),
            Self::Arc {
                circle,
                start,
                sweep,
            } => (circle.point_at(*start), circle.point_at(start + sweep)),
            Self::Samples(p) => (p[0], p[p.len() - 1]),
        }
    }

    /// The point of the piece nearest `p`, with its distance, and the piece split there
    /// when that point is not an end.
    fn nearest(&self, p: Point3) -> (f64, Option<(PathPiece, PathPiece)>) {
        const END: f64 = 1e-6;
        match self {
            &Self::Line(a, b) => {
                let d = b - a;
                let t = ((p - a).dot(&d) / d.norm_squared().max(1e-300)).clamp(0.0, 1.0);
                let q = a + d * t;
                let split =
                    (t > END && t < 1.0 - END).then_some((Self::Line(a, q), Self::Line(q, b)));
                ((p - q).norm(), split)
            }
            &Self::Arc {
                circle,
                start,
                sweep,
            } => {
                let local = circle.frame.to_local(&p);
                let angle = local.y.atan2(local.x);
                let along = if sweep >= 0.0 {
                    (angle - start).rem_euclid(TAU)
                } else {
                    (start - angle).rem_euclid(TAU)
                };
                let span = sweep.abs();
                let t = if along <= span {
                    along / span
                } else if along - span < TAU - along {
                    1.0
                } else {
                    0.0
                };
                let q = circle.point_at(start + sweep * t);
                let split = (t > END && t < 1.0 - END).then_some((
                    Self::Arc {
                        circle,
                        start,
                        sweep: sweep * t,
                    },
                    Self::Arc {
                        circle,
                        start: start + sweep * t,
                        sweep: sweep * (1.0 - t),
                    },
                ));
                ((p - q).norm(), split)
            }
            Self::Samples(points) => {
                let (k, d) = points
                    .iter()
                    .enumerate()
                    .map(|(i, q)| (i, (p - q).norm()))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .expect("samples are never empty");
                let split = (k > 0 && k + 1 < points.len()).then(|| {
                    (
                        Self::Samples(points[..=k].to_vec()),
                        Self::Samples(points[k..].to_vec()),
                    )
                });
                (d, split)
            }
        }
    }

    fn segment(&self, reversed: bool) -> Result<PathSegment, String> {
        Ok(match self {
            Self::Line(a, b) => {
                let (start, end) = if reversed { (*b, *a) } else { (*a, *b) };
                PathSegment::Line { start, end }
            }
            &Self::Arc {
                circle,
                start,
                sweep,
            } => {
                if reversed {
                    PathSegment::Arc {
                        circle,
                        start_angle: start + sweep,
                        sweep: -sweep,
                    }
                } else {
                    PathSegment::Arc {
                        circle,
                        start_angle: start,
                        sweep,
                    }
                }
            }
            Self::Samples(points) => {
                let mut v: Vec<Vector3> = points.iter().map(|p| p.coords).collect();
                if reversed {
                    v.reverse();
                }
                let curve = NurbsCurve3::interpolate(&v, 3, None).map_err(|e| e.to_string())?;
                PathSegment::Curve(Arc::new(curve))
            }
        })
    }
}

impl Regen<'_> {
    /// Remember the tools a feature combined, for patterns and mirrors of it.
    pub(super) fn record(
        &mut self,
        id: FeatureId,
        op: BodyOperation,
        targets: &[BodyId],
        solids: &[Named],
    ) {
        let groups = self.recorded.entry(id).or_default();
        match groups
            .iter_mut()
            .find(|r| r.op == op && r.targets == targets)
        {
            Some(r) => r.solids.extend_from_slice(solids),
            None => groups.push(Recorded {
                op,
                targets: targets.to_vec(),
                solids: solids.to_vec(),
            }),
        }
    }

    /// The extent of an extrude from `plane` along `dir` that stops at `target`.
    pub(super) fn to_object(
        &self,
        plane: &Frame3,
        dir: UnitVector3,
        target: &ExtentTarget,
    ) -> Result<Extent, String> {
        // Like Fusion 360, a point or parallel plane is reached on whichever side it lies.
        let towards = |d: f64| -> Result<Extent, String> {
            if d.abs() <= self.tol.linear {
                return Err("the object lies in the profile plane".into());
            }
            Ok(Extent::Distance {
                dir: if d > 0.0 { dir } else { -dir },
                distance: d.abs(),
            })
        };
        let distance_to = |origin: Point3, normal: Vector3| -> Result<Extent, String> {
            towards((origin - plane.origin).dot(&normal) / dir.dot(&normal))
        };
        let parallel = |n: &Vector3| plane.z.cross(n).norm() < 1e-9;
        match target {
            ExtentTarget::Point(p) => towards((self.point(p)? - plane.origin).dot(&dir)),
            ExtentTarget::Plane(PlaneRef::Face(r)) => {
                let (body, face, _) = self
                    .out
                    .resolve_face(r)
                    .ok_or("the face to extrude to no longer exists")?;
                let solid = &self.out.body(body).ok_or("its body is gone")?.solid;
                if let Some(c360_topology::geom::FaceSurface::Plane(p)) = solid.face_surface(face)
                    && parallel(&p.frame.z)
                {
                    return distance_to(p.frame.origin, p.frame.z.into_inner());
                }
                Ok(Extent::UpToFace {
                    dir,
                    body: Box::new(solid.clone()),
                    face,
                })
            }
            ExtentTarget::Plane(r) => {
                let f = self.plane(r)?;
                if !parallel(&f.z) {
                    return Err(
                        "extruding to a plane at an angle is not supported yet; pick a face".into(),
                    );
                }
                distance_to(f.origin, f.z.into_inner())
            }
        }
    }

    /// A tapered extrude of `profile` by `distance` along `dir` (the profile normal or its
    /// opposite): a loft to the profile offset by `distance × tan(taper)`, outwards for a
    /// positive angle as in Fusion 360.
    pub(super) fn tapered(
        &self,
        id: FeatureId,
        profile: &KernelProfile,
        dir: UnitVector3,
        distance: f64,
        taper: f64,
    ) -> Result<Named, String> {
        if dir.cross(&profile.plane.z).norm() > 1e-9 {
            return Err("a taper needs the extrude to run along the profile normal".into());
        }
        if taper.is_nan() || taper.abs() >= PI / 2.0 - 1e-3 {
            return Err("the taper angle must be between -90° and 90°".into());
        }
        let [region] = profile.regions.as_slice() else {
            return Err("a tapered extrude takes one profile region at a time".into());
        };
        if !region.holes.is_empty() {
            return Err("tapered extrudes of profiles with holes are not supported yet".into());
        }
        // A negative distance runs backwards; the angle keeps its meaning.
        let offset = offset_loop(&region.outer, distance.abs() * taper.tan())?;
        let mut far = profile.plane;
        far.origin += dir.into_inner() * distance;
        let top = KernelProfile {
            plane: far,
            regions: vec![Region {
                outer: offset,
                holes: Vec::new(),
            }],
        };
        let base = KernelProfile {
            plane: profile.plane,
            regions: vec![region.clone()],
        };
        let out = self
            .kernel
            .loft(&[base, top], self.tol)
            .map_err(|e| kernel_message(&e))?;
        Ok(distinct_sides(names::swept(id, out.solid, &out.history)))
    }

    pub(super) fn sweep(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        s: &SweepFeature,
    ) -> Outcome {
        let (profiles, mut warnings) = self.profiles(&s.profiles)?;
        let pieces = self.path_pieces(&s.path)?;
        let orientation = match s.orientation {
            SweepOrientation::Perpendicular => KernelOrientation::Perpendicular,
            SweepOrientation::Parallel => KernelOrientation::Parallel,
        };
        let mut tools = Vec::new();
        for profile in profiles {
            let path = chain(&pieces, profile_centre(&profile))?;
            let out = self
                .kernel
                .sweep(&profile, &path, orientation, self.tol)
                .map_err(|e| kernel_message(&e))?;
            tools.push(distinct_sides(names::swept(id, out.solid, &out.history)));
        }
        warnings.extend(self.combine(id, component, s.operation, &s.targets, tools)?);
        Ok(warnings)
    }

    /// The world-space pieces of a sweep path.
    fn path_pieces(&self, refs: &[SketchCurveRef]) -> Result<Vec<PathPiece>, String> {
        if refs.is_empty() {
            return Err("no path is selected".into());
        }
        let mut out = Vec::with_capacity(refs.len());
        for r in refs {
            let g = self
                .out
                .sketches
                .get(&r.sketch)
                .ok_or("the sketch with the path did not compute")?;
            let &e = g
                .entities
                .get(&r.curve)
                .ok_or("a path curve no longer exists")?;
            let sketch = &g.sketch;
            let (t0, t1) = sketch
                .curve_domain(e)
                .ok_or("a path curve is not a curve")?;
            let at = |t: f64| -> Result<Point3, String> {
                sketch
                    .curve_point(e, t)
                    .map(|p| g.to_world(p))
                    .ok_or_else(|| "a path curve is broken".to_string())
            };
            let kind = &sketch.entity(e).ok_or("a path curve is missing")?.kind;
            out.push(match kind {
                EntityKind::Line { .. } => PathPiece::Line(at(t0)?, at(t1)?),
                EntityKind::Circle { center, .. } | EntityKind::Arc { center, .. } => {
                    let c: Point2 = sketch.point(*center).ok_or("an arc has no centre")?;
                    let radius = (sketch.curve_point(e, t0).ok_or("an arc is broken")? - c).norm();
                    let frame = Frame3 {
                        origin: g.to_world(c),
                        ..g.frame
                    };
                    let circle = Circle3::new(frame, radius).map_err(|e| e.to_string())?;
                    PathPiece::Arc {
                        circle,
                        start: t0,
                        sweep: t1 - t0,
                    }
                }
                EntityKind::Ellipse { .. } | EntityKind::Spline { .. } => {
                    let n = 64;
                    PathPiece::Samples(
                        (0..=n)
                            .map(|i| at(t0 + (t1 - t0) * f64::from(i) / f64::from(n)))
                            .collect::<Result<_, _>>()?,
                    )
                }
                EntityKind::Point { .. } => return Err("a path curve is a point".into()),
            });
        }
        Ok(out)
    }

    pub(super) fn loft(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        l: &LoftFeature,
    ) -> Outcome {
        if l.sections.len() < 2 {
            return Err("a loft needs at least two profiles".into());
        }
        let (sections, mut warnings) = self.profiles(&l.sections)?;
        let out = self
            .kernel
            .loft(&sections, self.tol)
            .map_err(|e| kernel_message(&e))?;
        let tool = distinct_sides(names::swept(id, out.solid, &out.history));
        warnings.extend(self.combine(id, component, l.operation, &l.targets, vec![tool])?);
        Ok(warnings)
    }

    pub(super) fn hole(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        h: &HoleFeature,
    ) -> Outcome {
        let mut warnings = Vec::new();
        if let Some(spec) = &h.tap {
            warnings.extend(thread_warnings(spec)?);
        }
        if h.positions.is_empty() {
            return Err("no hole position is selected".into());
        }
        let frame = self.plane(&h.face)?;
        let w = if h.flip { frame.z } else { -frame.z };
        let radius = self.value(h.diameter)? / 2.0;
        if radius <= self.tol.linear {
            return Err("the hole diameter must be positive".into());
        }
        // The top of the hole, as (radius, depth) corners below the start plane.
        let mut top = vec![Point2::new(0.0, 0.0)];
        match &h.kind {
            HoleKind::Simple => top.push(Point2::new(radius, 0.0)),
            HoleKind::Counterbore { diameter, depth } => {
                let (r, d) = (self.value(*diameter)? / 2.0, self.value(*depth)?);
                if r <= radius + self.tol.linear {
                    return Err("the counterbore must be wider than the hole".into());
                }
                if d <= self.tol.linear {
                    return Err("the counterbore depth must be positive".into());
                }
                top.extend([
                    Point2::new(r, 0.0),
                    Point2::new(r, d),
                    Point2::new(radius, d),
                ]);
            }
            HoleKind::Countersink { diameter, angle } => {
                let (r, a) = (self.value(*diameter)? / 2.0, self.value(*angle)?);
                if r <= radius + self.tol.linear {
                    return Err("the countersink must be wider than the hole".into());
                }
                if !(a > 1e-3 && a < PI - 1e-3) {
                    return Err("the countersink angle must be between 0° and 180°".into());
                }
                let h = (r - radius) / (a / 2.0).tan();
                top.extend([Point2::new(r, 0.0), Point2::new(radius, h)]);
            }
        }
        let shoulder = top.last().map_or(0.0, |p| p.y);
        let mut tools = Vec::with_capacity(h.positions.len());
        for (instance, position) in h.positions.iter().enumerate() {
            let p = self.point(position)?;
            let centre = p - frame.z.into_inner() * frame.z.dot(&(p - frame.origin));
            let (depth, flat) = match &h.extent {
                HoleExtent::Distance { depth } => (self.value(*depth)?, false),
                HoleExtent::ThroughAll => {
                    let b = self.bounds(component);
                    if b.is_empty() {
                        return Err("there is no body to drill through".into());
                    }
                    let reach = corners(&b)
                        .iter()
                        .map(|c| (c - centre).dot(&w))
                        .fold(0.0, f64::max);
                    if reach <= self.tol.linear {
                        return Err("every body is behind the hole; try flipping".into());
                    }
                    (reach + 1.0, true)
                }
                HoleExtent::ToObject { plane } => {
                    let stop = self.plane(plane)?;
                    let along = w.dot(&stop.z);
                    if along.abs() < 1e-9 {
                        return Err("the hole runs parallel to the face it should stop at".into());
                    }
                    let d = (stop.origin - centre).dot(&stop.z) / along;
                    if d <= self.tol.linear {
                        return Err("the face to stop at is behind the hole; try flipping".into());
                    }
                    (d, false)
                }
            };
            if depth <= shoulder + self.tol.linear {
                return Err("the hole is not deeper than its counterbore or countersink".into());
            }
            let tip = self.value(h.tip_angle)?;
            let mut points = top.clone();
            points.push(Point2::new(radius, depth));
            if flat || tip >= PI - 1e-6 || tip <= 1e-3 {
                points.push(Point2::new(0.0, depth));
            } else {
                points.push(Point2::new(0.0, depth + radius / (tip / 2.0).tan()));
            }
            // Profile plane: x away from the axis, y down the hole.
            let u = frame.x.into_inner();
            let plane =
                Frame3::new(centre, u.cross(&w), u).ok_or("the hole plane is degenerate")?;
            let profile = KernelProfile::polygon(plane, &points);
            let axis = Axis {
                origin: centre,
                direction: w,
            };
            let out = self
                .kernel
                .revolve(&profile, &axis, TAU, self.tol)
                .map_err(|e| kernel_message(&e))?;
            tools.push(hole_names(
                id,
                instance as u32,
                names::swept(id, out.solid, &out.history),
            ));
        }
        warnings.extend(self.combine(id, component, BodyOperation::Cut, &h.targets, tools)?);
        Ok(warnings)
    }

    pub(super) fn thread(&mut self, t: &ThreadFeature) -> Outcome {
        if t.faces.is_empty() {
            return Err("no face is selected".into());
        }
        for r in &t.faces {
            let (body, face, _) = self
                .out
                .resolve_face(r)
                .ok_or("a threaded face no longer exists")?;
            let solid = &self.out.body(body).ok_or("its body is gone")?.solid;
            if !matches!(
                solid.face_surface(face),
                Some(c360_topology::geom::FaceSurface::Cylinder(_))
            ) {
                return Err("threads go on cylindrical faces".into());
            }
        }
        if !t.full_length {
            let length = t.length.ok_or("the thread length is missing")?;
            if self.value(length)? <= self.tol.linear {
                return Err("the thread length must be positive".into());
            }
        }
        thread_warnings(&t.spec)
    }

    pub(super) fn rectangular_pattern(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        p: &RectangularPatternFeature,
    ) -> Outcome {
        let first = self.offsets(&p.first)?;
        let second = match &p.second {
            Some(d) => self.offsets(d)?,
            None => vec![Vector3::zeros()],
        };
        if first.len() * second.len() > MAX_INSTANCES + 1 {
            return Err(format!("it would make more than {MAX_INSTANCES} copies"));
        }
        let mut placements = Vec::new();
        for a in &first {
            for b in &second {
                let v = a + b;
                if v.norm() > self.tol.linear {
                    placements.push(Placement::Rigid(Similarity3::from_isometry(
                        Isometry3::from_parts(Translation3::from(v), UnitQuaternion::identity()),
                        1.0,
                    )));
                }
            }
        }
        self.copy(id, component, &p.target, &placements)
    }

    /// The offsets of one pattern direction, the original's (zero) included.
    fn offsets(&self, d: &PatternDirection) -> Result<Vec<Vector3>, String> {
        let dir = self.axis(&d.axis)?.direction.into_inner();
        let n = self.count(d.count)?;
        let spacing = self.value(d.spacing)?;
        let range = if d.symmetric {
            -(n - 1)..=(n - 1)
        } else {
            0..=(n - 1)
        };
        Ok(range.map(|i| dir * (spacing * i as f64)).collect())
    }

    fn count(&self, param: crate::ids::ParamId) -> Result<i64, String> {
        let n = self.value(param)?.round();
        if !(1.0..=MAX_INSTANCES as f64).contains(&n) {
            return Err(format!("the quantity must be from 1 to {MAX_INSTANCES}"));
        }
        Ok(n as i64)
    }

    pub(super) fn circular_pattern(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        p: &CircularPatternFeature,
    ) -> Outcome {
        let axis = self.axis(&p.axis)?;
        let n = self.count(p.count)?;
        let angle = self.value(p.angle)?;
        let full = (angle.abs() - TAU).abs() < 1e-6;
        let step = if full {
            angle / n as f64
        } else if n > 1 {
            angle / (n - 1) as f64
        } else {
            0.0
        };
        let range = if p.symmetric && !full {
            -(n - 1)..=(n - 1)
        } else {
            0..=(n - 1)
        };
        let placements: Vec<Placement> = range
            .filter(|&i| i != 0)
            .map(|i| {
                let rotation = UnitQuaternion::from_axis_angle(&axis.direction, step * i as f64);
                Placement::Rigid(Similarity3::from_isometry(
                    Isometry3::rotation_wrt_point(rotation, axis.origin),
                    1.0,
                ))
            })
            .collect();
        self.copy(id, component, &p.target, &placements)
    }

    pub(super) fn mirror(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        m: &MirrorFeature,
    ) -> Outcome {
        let plane = self.plane(&m.plane)?;
        self.copy(id, component, &m.target, &[Placement::Mirror(plane)])
    }

    /// Copy `named` to `placement`; copy `instance` of feature `id` names its faces after
    /// the faces they copy.
    fn place(
        &self,
        id: FeatureId,
        named: &Named,
        placement: &Placement,
        instance: u32,
    ) -> Result<Named, String> {
        let copy = |key: &FaceKey| FaceKey {
            feature: id,
            role: FaceRole::Copy {
                source: Box::new(key.clone()),
                instance,
            },
        };
        let mut out = Named::default();
        match placement {
            Placement::Rigid(xf) => {
                // Transforms keep entity ids.
                out.solid = self
                    .kernel
                    .transform(&named.solid, xf)
                    .map_err(|e| kernel_message(&e))?
                    .solid;
                out.names = named.names.iter().map(|(f, k)| (*f, copy(k))).collect();
            }
            Placement::Mirror(plane) => {
                let mirrored = self
                    .kernel
                    .mirror(&named.solid, plane, self.tol)
                    .map_err(|e| kernel_message(&e))?;
                for (input, output) in &mirrored.history.modified {
                    if let (EntityRef::Face(f), EntityRef::Face(g)) = (input.entity, output)
                        && let Some(k) = named.names.get(&f)
                    {
                        out.names.insert(*g, copy(k));
                    }
                }
                out.solid = mirrored.solid;
            }
        }
        // Anything the history did not name still gets a name of this feature.
        let mut n = 0;
        for (f, _) in out.solid.faces() {
            out.names.entry(f).or_insert_with(|| {
                n += 1;
                copy(&FaceKey {
                    feature: id,
                    role: FaceRole::Generated(GeneratedRole::Other(n)),
                })
            });
        }
        Ok(out)
    }

    /// Put copies of a pattern or mirror target at `placements`.
    fn copy(
        &mut self,
        id: FeatureId,
        component: ComponentId,
        target: &PatternTarget,
        placements: &[Placement],
    ) -> Outcome {
        if placements.len() > MAX_INSTANCES {
            return Err(format!("it would make more than {MAX_INSTANCES} copies"));
        }
        match target {
            PatternTarget::Bodies(ids) => {
                if ids.is_empty() {
                    return Err("no body is selected".into());
                }
                if ids.len() * placements.len() > MAX_INSTANCES {
                    return Err(format!("it would make more than {MAX_INSTANCES} copies"));
                }
                let mut copies = Vec::new();
                for body in ids {
                    let named = self
                        .out
                        .body(*body)
                        .ok_or("a body it copies no longer exists")?
                        .named();
                    for (i, p) in placements.iter().enumerate() {
                        copies.push(self.place(id, &named, p, i as u32 + 1)?);
                    }
                }
                self.add_bodies(id, component, copies);
                Ok(Vec::new())
            }
            PatternTarget::Features(features) => {
                if features.is_empty() {
                    return Err("no feature is selected".into());
                }
                // Copies grouped by how their feature combined them.
                let mut groups: Vec<(BodyOperation, Vec<BodyId>, Vec<Named>)> = Vec::new();
                for f in features {
                    let name = self
                        .doc
                        .feature(*f)
                        .map_or_else(|| "a feature".to_string(), |n| n.feature.name.clone());
                    let recorded = self
                        .recorded
                        .get(f)
                        .ok_or_else(|| format!("{name} made no geometry to copy"))?
                        .clone();
                    for r in recorded {
                        if r.op == BodyOperation::Intersect {
                            return Err(format!("{name} is an intersect, which cannot be copied"));
                        }
                        let mut copies = Vec::new();
                        for (i, p) in placements.iter().enumerate() {
                            for s in &r.solids {
                                copies.push(self.place(id, s, p, i as u32 + 1)?);
                            }
                        }
                        match groups
                            .iter_mut()
                            .find(|(op, targets, _)| *op == r.op && *targets == r.targets)
                        {
                            Some(g) => g.2.extend(copies),
                            None => groups.push((r.op, r.targets, copies)),
                        }
                    }
                }
                let mut warnings = Vec::new();
                for (op, targets, tools) in groups {
                    warnings.extend(self.combine(id, component, op, &targets, tools)?);
                }
                Ok(warnings)
            }
            PatternTarget::Faces(_) => {
                Err("copying faces is not supported yet; copy the feature or the body".into())
            }
        }
    }
}

/// Number the side faces that share a name (one profile curve swept into several faces:
/// a circle lofted as quarters, a sweep with one face per path segment) in face order.
fn distinct_sides(mut named: Named) -> Named {
    let mut seen: std::collections::BTreeMap<(FeatureId, u32), u32> =
        std::collections::BTreeMap::new();
    for key in named.names.values_mut() {
        let feature = key.feature;
        if let FaceRole::Generated(GeneratedRole::Side { curve, segment }) = &mut key.role {
            let n = seen.entry((feature, curve.0)).or_insert(0);
            *segment = *n;
            *n += 1;
        }
    }
    named
}

/// Name the faces of hole `instance` after their place in the drill profile.
fn hole_names(feature: FeatureId, instance: u32, mut named: Named) -> Named {
    for key in named.names.values_mut() {
        let part = match &key.role {
            FaceRole::Generated(GeneratedRole::Side { curve, .. }) => curve.0,
            FaceRole::Generated(GeneratedRole::Other(n)) => 100 + n,
            _ => 200,
        };
        *key = FaceKey {
            feature,
            role: FaceRole::Generated(GeneratedRole::Hole { instance, part }),
        };
    }
    named
}

/// Warnings about a thread size, or an error if the size is unknown.
fn thread_warnings(spec: &ThreadSpec) -> Outcome {
    let size = crate::threads::find(&spec.designation)
        .ok_or_else(|| format!("{} is not a known thread size", spec.designation))?;
    if size.standard != spec.standard {
        return Err(format!(
            "{} is not in the chosen thread family",
            spec.designation
        ));
    }
    Ok(if spec.modeled {
        vec!["modeled threads are not supported yet; the thread is recorded only".into()]
    } else {
        Vec::new()
    })
}

/// A closed chain of lines and arcs offset outwards by `delta` (inwards when negative),
/// with corners extended or trimmed to meet.
fn offset_loop(curves: &[ProfileCurve], delta: f64) -> Result<Vec<ProfileCurve>, String> {
    let collapse = || "the taper closes the profile up".to_string();
    // Orientation from the polyline area: right of travel is outside for a CCW loop.
    let area = signed_area(curves);
    let o = if area > 0.0 { delta } else { -delta };
    let mut out: Vec<ProfileCurve> = Vec::with_capacity(curves.len());
    for c in curves {
        let segment = match c.segment {
            ProfileSegment::Line { start, end } => {
                let d = end - start;
                let n = Vector2::new(d.y, -d.x) / d.norm().max(1e-300);
                ProfileSegment::Line {
                    start: start + n * o,
                    end: end + n * o,
                }
            }
            ProfileSegment::Arc {
                circle,
                start_angle,
                sweep,
            } => {
                // Travelling counter-clockwise the centre is on the left.
                let radius = if sweep > 0.0 {
                    circle.radius + o
                } else {
                    circle.radius - o
                };
                if radius <= 1e-9 {
                    return Err(collapse());
                }
                ProfileSegment::Arc {
                    circle: Circle2 { radius, ..circle },
                    start_angle,
                    sweep,
                }
            }
        };
        out.push(ProfileCurve {
            segment,
            source: c.source,
        });
    }
    // Make neighbours meet again where they no longer touch.
    let n = out.len();
    for i in 0..n {
        let j = (i + 1) % n;
        if i == j {
            break;
        }
        let (e, s) = (out[i].segment.point_at(1.0), out[j].segment.point_at(0.0));
        if (e - s).norm() <= 1e-9 * (1.0 + e.coords.norm()) {
            continue;
        }
        let corner = curves[j].segment.point_at(0.0);
        let x = crossings(&out[i].segment, &out[j].segment)
            .into_iter()
            .min_by(|a, b| (a - corner).norm().total_cmp(&(b - corner).norm()))
            .ok_or_else(collapse)?;
        set_end(&mut out[i].segment, x);
        set_start(&mut out[j].segment, x);
    }
    // An inward taper that is too steep turns sides around instead of closing them.
    for (a, b) in curves.iter().zip(&out) {
        let kept = match (a.segment, b.segment) {
            (ProfileSegment::Line { start, end }, ProfileSegment::Line { start: s2, end: e2 }) => {
                (e2 - s2).dot(&(end - start)) > 0.0
            }
            (ProfileSegment::Arc { sweep, .. }, ProfileSegment::Arc { sweep: sweep2, .. }) => {
                // A trimmed arc that wrapped round to nearly a full turn has turned over.
                let full = |x: f64| x.abs() >= TAU - 1e-6;
                sweep * sweep2 > 0.0 && (full(sweep) || !full(sweep2))
            }
            _ => true,
        };
        if !kept {
            return Err(collapse());
        }
    }
    let after = signed_area(&out);
    if after * area <= 0.0 || after.abs() < 1e-9 * area.abs() {
        return Err(collapse());
    }
    Ok(out)
}

/// Twice the signed area of a closed loop, from a polyline through each curve.
fn signed_area(curves: &[ProfileCurve]) -> f64 {
    let mut area = 0.0;
    for c in curves {
        let n = 16;
        for i in 0..n {
            let (a, b) = (
                c.segment.point_at(i as f64 / n as f64),
                c.segment.point_at((i + 1) as f64 / n as f64),
            );
            area += a.coords.perp(&b.coords);
        }
    }
    area
}

/// Where the carriers (infinite line, full circle) of two segments cross.
fn crossings(a: &ProfileSegment, b: &ProfileSegment) -> Vec<Point2> {
    enum Carrier {
        Line(Point2, Vector2),
        Circle(Point2, f64),
    }
    let carrier = |s: &ProfileSegment| match *s {
        ProfileSegment::Line { start, end } => Carrier::Line(start, end - start),
        ProfileSegment::Arc { circle, .. } => Carrier::Circle(circle.center, circle.radius),
    };
    let line_circle = |p: Point2, d: Vector2, c: Point2, r: f64| -> Vec<Point2> {
        let dd = d.norm_squared();
        let t0 = (c - p).dot(&d) / dd;
        let foot = p + d * t0;
        let h2 = r * r - (c - foot).norm_squared();
        if h2 < 0.0 {
            return Vec::new();
        }
        let h = (h2 / dd).sqrt();
        vec![foot + d * h, foot - d * h]
    };
    match (carrier(a), carrier(b)) {
        (Carrier::Line(p, d), Carrier::Line(q, e)) => {
            let den = d.perp(&e);
            if den.abs() < 1e-12 * d.norm() * e.norm() {
                return Vec::new();
            }
            vec![p + d * ((q - p).perp(&e) / den)]
        }
        (Carrier::Line(p, d), Carrier::Circle(c, r))
        | (Carrier::Circle(c, r), Carrier::Line(p, d)) => line_circle(p, d, c, r),
        (Carrier::Circle(c1, r1), Carrier::Circle(c2, r2)) => {
            let v = c2 - c1;
            let dist = v.norm();
            if dist < 1e-12 || dist > r1 + r2 || dist < (r1 - r2).abs() {
                return Vec::new();
            }
            let a = (r1 * r1 - r2 * r2 + dist * dist) / (2.0 * dist);
            let h = (r1 * r1 - a * a).max(0.0).sqrt();
            let m = c1 + v * (a / dist);
            let perp = Vector2::new(-v.y, v.x) / dist;
            vec![m + perp * h, m - perp * h]
        }
    }
}

fn arc_angle(circle: &Circle2, p: Point2) -> f64 {
    let x = circle.x_axis.into_inner();
    let y = Vector2::new(-x.y, x.x);
    let d = p - circle.center;
    d.dot(&y).atan2(d.dot(&x))
}

/// Move the end of a segment to `p` (on its carrier).
fn set_end(s: &mut ProfileSegment, p: Point2) {
    match s {
        ProfileSegment::Line { end, .. } => *end = p,
        ProfileSegment::Arc {
            circle,
            start_angle,
            sweep,
        } => {
            let e = arc_angle(circle, p);
            let d = (e - *start_angle).rem_euclid(TAU);
            *sweep = if *sweep > 0.0 { d } else { d - TAU };
        }
    }
}

/// Move the start of a segment to `p` (on its carrier), keeping its end.
fn set_start(s: &mut ProfileSegment, p: Point2) {
    match s {
        ProfileSegment::Line { start, .. } => *start = p,
        ProfileSegment::Arc {
            circle,
            start_angle,
            sweep,
        } => {
            let end = *start_angle + *sweep;
            let a = arc_angle(circle, p);
            let d = (end - a).rem_euclid(TAU);
            *start_angle = a;
            *sweep = if *sweep > 0.0 { d } else { d - TAU };
        }
    }
}

/// A point near the middle of a profile, in model space.
fn profile_centre(profile: &KernelProfile) -> Point3 {
    let mut sum = Vector3::zeros();
    let mut n = 0.0;
    for region in &profile.regions {
        for c in &region.outer {
            let p = match &c.segment {
                ProfileSegment::Line { start, .. } => *start,
                s => s.point_at(0.0),
            };
            sum += profile.plane.to_world(&Point3::new(p.x, p.y, 0.0)).coords;
            n += 1.0;
        }
    }
    if n == 0.0 {
        profile.plane.origin
    } else {
        Point3::from(sum / n)
    }
}

/// Chain path pieces into one path, starting at the end nearest `near`.
fn chain(pieces: &[PathPiece], near: Point3) -> Result<SweepPath, String> {
    let ends: Vec<(Point3, Point3)> = pieces.iter().map(PathPiece::ends).collect();
    let scale = ends
        .iter()
        .map(|(a, b)| a.coords.norm().max(b.coords.norm()))
        .fold(1.0, f64::max);
    let tol = 1e-7 * scale;
    let meets = |p: &Point3, q: &Point3| (p - q).norm() <= tol;
    let free = |i: usize, p: &Point3| {
        !ends
            .iter()
            .enumerate()
            .any(|(j, (a, b))| (j != i && (meets(p, a) || meets(p, b))) || (j == i && meets(a, b)))
    };
    let mut candidates: Vec<(usize, bool)> = Vec::new();
    for (i, (a, b)) in ends.iter().enumerate() {
        if free(i, a) {
            candidates.push((i, false));
        }
        if free(i, b) {
            candidates.push((i, true));
        }
    }
    if candidates.len() > 2 {
        return Err("the path branches or is not one connected chain".into());
    }
    if candidates.is_empty() {
        // Closed: start where the path passes nearest the profile, splitting a piece there
        // if need be, since the profile is carried rigidly from the start point.
        let nearest = pieces
            .iter()
            .enumerate()
            .map(|(i, piece)| (i, piece.nearest(near)))
            .min_by(|a, b| a.1.0.total_cmp(&b.1.0));
        if let Some((i, (_, Some((first, second))))) = nearest {
            let mut split = pieces.to_vec();
            split.splice(i..=i, [first, second]);
            return chain(&split, near);
        }
        candidates = (0..pieces.len())
            .flat_map(|i| [(i, false), (i, true)])
            .collect();
    }
    let start_of = |&(i, at_end): &(usize, bool)| if at_end { ends[i].1 } else { ends[i].0 };
    let &(first, reversed) = candidates
        .iter()
        .min_by(|x, y| {
            (start_of(x) - near)
                .norm()
                .total_cmp(&(start_of(y) - near).norm())
        })
        .ok_or("no path is selected")?;
    let mut used = vec![false; pieces.len()];
    let mut segments = vec![pieces[first].segment(reversed)?];
    used[first] = true;
    let mut at = if reversed {
        ends[first].0
    } else {
        ends[first].1
    };
    while let Some((i, rev)) = (0..pieces.len()).find_map(|i| {
        if used[i] {
            None
        } else if meets(&ends[i].0, &at) {
            Some((i, false))
        } else if meets(&ends[i].1, &at) {
            Some((i, true))
        } else {
            None
        }
    }) {
        used[i] = true;
        segments.push(pieces[i].segment(rev)?);
        at = if rev { ends[i].0 } else { ends[i].1 };
    }
    if used.iter().any(|u| !u) {
        return Err("the path is not one connected chain".into());
    }
    Ok(SweepPath { segments })
}
