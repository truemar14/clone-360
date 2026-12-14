//! The joint solver: moves occurrences until every joint, rigid group and motion link
//! holds.
//!
//! Unknowns are the placements (relative to their parent) of the occurrences that joints
//! and rigid groups name, except grounded ones. Each joint contributes residuals on the
//! relative transform `G = (W₂·f₂)⁻¹ · (W₁·f₁)` of its two origins, zero when `G` is a
//! motion the joint allows (a rotation about Z for a revolute joint, and so on). The
//! system is solved by damped Gauss-Newton (Levenberg-Marquardt) with a numeric Jacobian.
//! Steps are weighted so that occurrences far from the ground move before ones close to
//! it, which reproduces Fusion's "component one moves to component two" and keeps
//! solutions close to where things were.
//!
//! Driving a joint is a solve with an extra residual; long drives are split into short
//! steps so revolute angles can be followed past half a turn and motion links stay
//! consistent. Limits are enforced by an active set: a motion that ends past its limit is
//! pinned to it and the system solved again.

use std::collections::{BTreeMap, BTreeSet};

use c360_core_math::nalgebra::{DMatrix, DVector, Translation3, UnitQuaternion};
use c360_core_math::{Rigid3, Vector3};

use crate::ids::{FeatureId, OccurrenceId};
use crate::joint::{Dof, DofLimits, JointType};

/// A joint ready to solve.
#[derive(Debug, Clone, PartialEq)]
pub struct SolverJoint {
    /// The joint feature.
    pub id: FeatureId,
    /// The motion it leaves free.
    pub kind: JointType,
    /// Component one's occurrence path.
    pub one: Vec<OccurrenceId>,
    /// Component one's joint frame in its component's space, with flip, angle and
    /// offset already applied.
    pub one_frame: Rigid3,
    /// Component two's occurrence path.
    pub two: Vec<OccurrenceId>,
    /// Component two's joint frame in its component's space.
    pub two_frame: Rigid3,
    /// Limits of each motion, in the order of [`JointType::dofs`].
    pub limits: Vec<DofLimits>,
    /// Hold the free motions where they are.
    pub locked: bool,
}

/// A rigid group ready to solve.
#[derive(Debug, Clone, PartialEq)]
pub struct SolverGroup {
    /// The rigid group feature.
    pub id: FeatureId,
    /// The occurrence paths that move together.
    pub members: Vec<Vec<OccurrenceId>>,
}

/// A motion link ready to solve: `Δsecond = ratio · Δfirst`.
#[derive(Debug, Clone, PartialEq)]
pub struct SolverLink {
    /// The motion link feature.
    pub id: FeatureId,
    /// Driving joint and motion index.
    pub first: (FeatureId, usize),
    /// Driven joint and motion index.
    pub second: (FeatureId, usize),
    /// How far `second` moves per unit of `first`.
    pub ratio: f64,
}

/// Everything the solver needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Assembly {
    /// The placement of every occurrence in its parent.
    pub placements: BTreeMap<OccurrenceId, Rigid3>,
    /// Occurrences that never move.
    pub grounded: BTreeSet<OccurrenceId>,
    /// Joints, in timeline order.
    pub joints: Vec<SolverJoint>,
    /// Rigid groups.
    pub groups: Vec<SolverGroup>,
    /// Motion links.
    pub links: Vec<SolverLink>,
    /// A typical size of the assembly in mm, to weigh rotations against translations.
    pub scale: f64,
    /// Points being dragged (filled from [`Request::pulls`] while solving).
    pub pulls: Vec<Pull>,
}

/// Drag a point of an occurrence toward a target: the solver moves the mechanism as far
/// as its joints allow, as close to the target as it can get.
#[derive(Debug, Clone, PartialEq)]
pub struct Pull {
    /// The occurrence path dragged.
    pub path: Vec<OccurrenceId>,
    /// The grabbed point, in the dragged component's space.
    pub point: c360_core_math::Point3,
    /// Where the pointer wants it, in the world.
    pub target: c360_core_math::Point3,
}

/// Move one motion of a joint by `delta` (mm or radians) from where it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    /// The joint.
    pub joint: FeatureId,
    /// Index into its [`JointType::dofs`].
    pub dof: usize,
    /// How far to move it.
    pub delta: f64,
}

/// What to do besides satisfying the joints.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    /// Motions to drive.
    pub drives: Vec<Drive>,
    /// Occurrences that should move only if nothing else can.
    pub anchors: BTreeSet<OccurrenceId>,
    /// Points to drag.
    pub pulls: Vec<Pull>,
}

/// The result of a solve.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Solution {
    /// The placement of every occurrence in its parent (unchanged ones included).
    pub placements: BTreeMap<OccurrenceId, Rigid3>,
    /// The value of every motion of every joint, in the order of [`JointType::dofs`].
    pub values: BTreeMap<FeatureId, Vec<f64>>,
    /// Joints, groups and links that could not be satisfied, with the reason.
    pub failed: BTreeMap<FeatureId, String>,
    /// Joint motions that ended at a limit.
    pub at_limit: BTreeSet<(FeatureId, usize)>,
}

impl Solution {
    /// Occurrences whose placement differs from `before` by more than `tol` (mm, or
    /// radians scaled by `scale`).
    pub fn moved(&self, before: &Assembly, tol: f64) -> Vec<OccurrenceId> {
        self.placements
            .iter()
            .filter(|(o, p)| {
                before
                    .placements
                    .get(o)
                    .is_none_or(|q| distance(p, q, before.scale) > tol)
            })
            .map(|(o, _)| *o)
            .collect()
    }
}

/// How far apart two placements are: translation plus rotation angle times `scale`.
pub fn distance(a: &Rigid3, b: &Rigid3, scale: f64) -> f64 {
    (a.translation.vector - b.translation.vector).norm() + a.rotation.angle_to(&b.rotation) * scale
}

/// The rotation of a flipped joint origin: half a turn about X.
pub fn flip_rotation() -> Rigid3 {
    Rigid3::from_parts(
        Translation3::identity(),
        UnitQuaternion::from_axis_angle(&Vector3::x_axis(), std::f64::consts::PI),
    )
}

/// The adjustment of component one's joint origin: joint origins meet face to face (Z
/// against Z) unless `flip`, then turned by `angle` about Z and moved by `offset`
/// along it. Component one's solver frame is its origin times the inverse of this.
pub fn joint_adjustment(flip: bool, angle: f64, offset: f64) -> Rigid3 {
    let turn = Rigid3::from_parts(
        Translation3::new(0.0, 0.0, offset),
        UnitQuaternion::from_axis_angle(&Vector3::z_axis(), angle),
    );
    if flip { turn } else { turn * flip_rotation() }
}

/// The motion of a joint: where component one's origin sits in component two's.
pub fn joint_motion(kind: JointType, values: &[f64]) -> Rigid3 {
    let v = |i: usize| values.get(i).copied().unwrap_or(0.0);
    let (t, angle) = match kind {
        JointType::Rigid | JointType::Ball => (Vector3::zeros(), 0.0),
        JointType::Revolute => (Vector3::zeros(), v(0)),
        JointType::Slider => (Vector3::new(0.0, 0.0, v(0)), 0.0),
        JointType::Cylindrical => (Vector3::new(0.0, 0.0, v(1)), v(0)),
        JointType::PinSlot => (Vector3::new(v(1), 0.0, 0.0), v(0)),
        JointType::Planar => (Vector3::new(v(0), v(1), 0.0), v(2)),
    };
    Rigid3::from_parts(
        Translation3::from(t),
        UnitQuaternion::from_axis_angle(&Vector3::z_axis(), angle),
    )
}

/// The value of motion `dof` in relative transform `g` (angles in (−π, π]).
pub fn dof_value(g: &Rigid3, dof: Dof) -> f64 {
    let t = g.translation.vector;
    match dof {
        Dof::RotateZ => {
            let x = g.rotation * Vector3::x();
            x.y.atan2(x.x)
        }
        Dof::SlideX => t.x,
        Dof::SlideY => t.y,
        Dof::SlideZ => t.z,
    }
}

/// `a` wrapped into (−π, π].
pub fn wrap_angle(a: f64) -> f64 {
    use std::f64::consts::{PI, TAU};
    let r = a.rem_euclid(TAU);
    if r > PI { r - TAU } else { r }
}

/// World placement of an occurrence path.
fn world(placements: &BTreeMap<OccurrenceId, Rigid3>, path: &[OccurrenceId]) -> Rigid3 {
    path.iter().fold(Rigid3::identity(), |w, o| {
        w * placements.get(o).copied().unwrap_or_else(Rigid3::identity)
    })
}

impl SolverJoint {
    /// The relative transform of the joint in `placements`.
    fn relative(&self, placements: &BTreeMap<OccurrenceId, Rigid3>) -> Rigid3 {
        let a = world(placements, &self.two) * self.two_frame;
        let b = world(placements, &self.one) * self.one_frame;
        a.inverse() * b
    }
}

/// One block of residuals.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Term {
    /// The constraints of joint `i`.
    Joint(usize),
    /// Member `m` of group `g` stays where it was relative to member 0.
    Group(usize, usize),
    /// Link `i`.
    Link(usize),
    /// Motion `dof` of joint `joint` at `target` (unwrapped).
    Hold {
        joint: usize,
        dof: usize,
        target: f64,
    },
    /// Pull `i` (weak: joints win).
    Pull(usize),
}

/// How much a drag counts against the joints in the first, compromise pass.
const PULL_WEIGHT: f64 = 0.05;

/// Angle bookkeeping for one solve step: unwrapped values follow wrapped ones from a
/// reference taken at the start of the step.
struct Tracker {
    /// Per joint and motion: (wrapped value at the reference, unwrapped value there).
    reference: Vec<Vec<(f64, f64)>>,
}

impl Tracker {
    fn new(asm: &Assembly, placements: &BTreeMap<OccurrenceId, Rigid3>) -> Self {
        let reference = asm
            .joints
            .iter()
            .map(|j| {
                let g = j.relative(placements);
                j.kind
                    .dofs()
                    .iter()
                    .map(|&d| {
                        let v = dof_value(&g, d);
                        (v, v)
                    })
                    .collect()
            })
            .collect();
        Self { reference }
    }

    /// Re-reference at `placements`, keeping unwrapped values continuous.
    fn advance(&mut self, asm: &Assembly, placements: &BTreeMap<OccurrenceId, Rigid3>) {
        for (j, joint) in asm.joints.iter().enumerate() {
            let g = joint.relative(placements);
            for (k, &d) in joint.kind.dofs().iter().enumerate() {
                let v = self.value(j, k, d, &g);
                self.reference[j][k] = (dof_value(&g, d), v);
            }
        }
    }

    /// The unwrapped value of motion `k` of joint `j` at relative transform `g`.
    fn value(&self, j: usize, k: usize, dof: Dof, g: &Rigid3) -> f64 {
        let (w0, u0) = self.reference[j][k];
        let w = dof_value(g, dof);
        if dof.is_angle() {
            u0 + wrap_angle(w - w0)
        } else {
            w
        }
    }

    fn values(&self, asm: &Assembly, placements: &BTreeMap<OccurrenceId, Rigid3>) -> Vec<Vec<f64>> {
        asm.joints
            .iter()
            .enumerate()
            .map(|(j, joint)| {
                let g = joint.relative(placements);
                joint
                    .kind
                    .dofs()
                    .iter()
                    .enumerate()
                    .map(|(k, &d)| self.value(j, k, d, &g))
                    .collect()
            })
            .collect()
    }
}

/// The residuals of one term, appended to `out` (mm; rotations scaled by `scale`).
#[allow(clippy::too_many_arguments)]
fn residuals(
    asm: &Assembly,
    term: Term,
    placements: &BTreeMap<OccurrenceId, Rigid3>,
    start: &BTreeMap<OccurrenceId, Rigid3>,
    tracker: &Tracker,
    origin_values: &[Vec<f64>],
    out: &mut Vec<f64>,
) {
    let l = asm.scale;
    match term {
        Term::Joint(i) => {
            let j = &asm.joints[i];
            let g = j.relative(placements);
            let t = g.translation.vector;
            let ez = g.rotation * Vector3::z() - Vector3::z();
            let ex = g.rotation * Vector3::x() - Vector3::x();
            let axis = |out: &mut Vec<f64>| out.extend(ez.iter().map(|v| v * l));
            let twist = |out: &mut Vec<f64>| out.extend(ex.iter().map(|v| v * l));
            match j.kind {
                JointType::Rigid => {
                    out.extend(t.iter());
                    axis(out);
                    twist(out);
                }
                JointType::Revolute => {
                    out.extend(t.iter());
                    axis(out);
                }
                JointType::Slider => {
                    out.extend([t.x, t.y]);
                    axis(out);
                    twist(out);
                }
                JointType::Cylindrical => {
                    out.extend([t.x, t.y]);
                    axis(out);
                }
                JointType::PinSlot => {
                    out.extend([t.y, t.z]);
                    axis(out);
                }
                JointType::Planar => {
                    out.push(t.z);
                    axis(out);
                }
                JointType::Ball => out.extend(t.iter()),
            }
        }
        Term::Group(g, m) => {
            let members = &asm.groups[g].members;
            let rel = |p: &BTreeMap<OccurrenceId, Rigid3>| {
                world(p, &members[0]).inverse() * world(p, &members[m])
            };
            let now = rel(placements);
            let was = rel(start);
            out.extend((now.translation.vector - was.translation.vector).iter());
            for v in [Vector3::x(), Vector3::z()] {
                let d = now.rotation * v - was.rotation * v;
                out.extend(d.iter().map(|x| x * l));
            }
        }
        Term::Link(i) => {
            let link = &asm.links[i];
            let value = |(f, k): (FeatureId, usize)| -> Option<(f64, f64, bool)> {
                let j = asm.joints.iter().position(|j| j.id == f)?;
                let dof = *asm.joints[j].kind.dofs().get(k)?;
                let g = asm.joints[j].relative(placements);
                Some((
                    tracker.value(j, k, dof, &g),
                    origin_values[j][k],
                    dof.is_angle(),
                ))
            };
            if let (Some((a, a0, _)), Some((b, b0, b_angle))) =
                (value(link.first), value(link.second))
            {
                out.push(((b - b0) - link.ratio * (a - a0)) * if b_angle { l } else { 1.0 });
            } else {
                out.push(0.0);
            }
        }
        Term::Pull(i) => {
            let p = &asm.pulls[i];
            let d: Vector3 = world(placements, &p.path) * p.point - p.target;
            out.extend(d.iter().map(|v| v * PULL_WEIGHT));
        }
        Term::Hold { joint, dof, target } => {
            let j = &asm.joints[joint];
            let d = j.kind.dofs()[dof];
            let g = j.relative(placements);
            let v = tracker.value(joint, dof, d, &g);
            out.push((v - target) * if d.is_angle() { l } else { 1.0 });
        }
    }
}

/// Which occurrences each term depends on.
fn term_occurrences(asm: &Assembly, term: Term) -> Vec<OccurrenceId> {
    let mut out: Vec<OccurrenceId> = Vec::new();
    let joint = |i: usize, out: &mut Vec<OccurrenceId>| {
        out.extend(asm.joints[i].one.iter().copied());
        out.extend(asm.joints[i].two.iter().copied());
    };
    match term {
        Term::Joint(i) | Term::Hold { joint: i, .. } => joint(i, &mut out),
        Term::Group(g, m) => {
            out.extend(asm.groups[g].members[0].iter().copied());
            out.extend(asm.groups[g].members[m].iter().copied());
        }
        Term::Pull(i) => out.extend(asm.pulls[i].path.iter().copied()),
        Term::Link(i) => {
            for f in [asm.links[i].first.0, asm.links[i].second.0] {
                if let Some(j) = asm.joints.iter().position(|j| j.id == f) {
                    joint(j, &mut out);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Move occurrence `occ` by a small motion `d` (translation, then rotation about its own
/// origin scaled by `1/scale`).
fn perturb(p: &Rigid3, d: &[f64], scale: f64) -> Rigid3 {
    let rot = UnitQuaternion::from_scaled_axis(Vector3::new(d[3], d[4], d[5]) / scale);
    Rigid3::from_parts(
        Translation3::from(p.translation.vector + Vector3::new(d[0], d[1], d[2])),
        rot * p.rotation,
    )
}

struct System<'a> {
    asm: &'a Assembly,
    terms: Vec<Term>,
    /// Residual count and occurrences of each term.
    layout: Vec<(usize, usize, Vec<OccurrenceId>)>,
    free: Vec<OccurrenceId>,
    /// How hard each free occurrence is to move.
    stiffness: Vec<f64>,
}

impl System<'_> {
    fn eval(
        &self,
        placements: &BTreeMap<OccurrenceId, Rigid3>,
        start: &BTreeMap<OccurrenceId, Rigid3>,
        tracker: &Tracker,
        origin: &[Vec<f64>],
        only: Option<OccurrenceId>,
        out: &mut [f64],
    ) {
        let mut buf = Vec::new();
        for (t, (offset, len, occs)) in self.terms.iter().zip(&self.layout) {
            if only.is_some_and(|o| !occs.contains(&o)) {
                continue;
            }
            buf.clear();
            residuals(self.asm, *t, placements, start, tracker, origin, &mut buf);
            out[*offset..offset + len].copy_from_slice(&buf[..*len]);
        }
    }
}

/// Solve the assembly for a request. Placements not named by any joint or group are
/// returned unchanged.
pub fn solve(asm: &Assembly, request: &Request) -> Solution {
    let mut placements = asm.placements.clone();
    let scale = asm.scale.max(1.0);
    let asm_scaled;
    let asm = if (asm.scale - scale).abs() > 0.0 || !request.pulls.is_empty() {
        asm_scaled = Assembly {
            scale,
            pulls: request.pulls.clone(),
            ..asm.clone()
        };
        &asm_scaled
    } else {
        asm
    };

    let free = free_occurrences(asm);
    let mut stiffness = stiffness(asm, &free, &request.anchors);
    // A dragged occurrence moves before anything else.
    for p in &asm.pulls {
        if let Some(i) = p.path.last().and_then(|o| free.iter().position(|f| f == o)) {
            stiffness[i] *= 1e-3;
        }
    }
    // Rigid groups keep the relative placements they had before anything moved.
    let start = placements.clone();
    snap_misaligned(asm, &free, &stiffness, &mut placements);

    let mut tracker = Tracker::new(asm, &placements);
    let origin = tracker.values(asm, &placements);

    // Split long drives into steps short enough to follow angles.
    let max_ratio = asm
        .links
        .iter()
        .map(|l| l.ratio.abs())
        .fold(1.0_f64, f64::max);
    let steps = request
        .drives
        .iter()
        .map(|d| {
            let dof = asm
                .joints
                .iter()
                .find(|j| j.id == d.joint)
                .and_then(|j| j.kind.dofs().get(d.dof).copied());
            let size = match dof {
                Some(x) if x.is_angle() => d.delta.abs() / 0.4,
                Some(_) => d.delta.abs() / (0.2 * scale),
                None => 0.0,
            };
            (size * max_ratio).ceil() as usize
        })
        .max()
        .unwrap_or(0)
        .clamp(1, 2000);

    let mut failed: BTreeMap<FeatureId, String> = BTreeMap::new();
    let mut active: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for step in 1..=steps {
        let fraction = step as f64 / steps as f64;
        let mut terms: Vec<Term> = Vec::new();
        for (i, j) in asm.joints.iter().enumerate() {
            terms.push(Term::Joint(i));
            if j.locked {
                for (k, &target) in origin[i].iter().enumerate() {
                    terms.push(Term::Hold {
                        joint: i,
                        dof: k,
                        target,
                    });
                }
            }
        }
        for (g, group) in asm.groups.iter().enumerate() {
            for m in 1..group.members.len() {
                terms.push(Term::Group(g, m));
            }
        }
        for i in 0..asm.links.len() {
            terms.push(Term::Link(i));
        }
        let mut driven: BTreeSet<(usize, usize)> = BTreeSet::new();
        for d in &request.drives {
            let Some(i) = asm.joints.iter().position(|j| j.id == d.joint) else {
                continue;
            };
            if d.dof >= asm.joints[i].kind.dofs().len() || asm.joints[i].locked {
                continue;
            }
            let target = asm.joints[i]
                .limits
                .get(d.dof)
                .map_or(origin[i][d.dof] + d.delta * fraction, |l| {
                    l.clamp(origin[i][d.dof] + d.delta * fraction)
                });
            driven.insert((i, d.dof));
            terms.push(Term::Hold {
                joint: i,
                dof: d.dof,
                target,
            });
        }
        // Limits: pin what went past, then solve again.
        for _round in 0..4 {
            let mut all = terms.clone();
            for (&(joint, dof), &target) in &active {
                if !driven.contains(&(joint, dof)) {
                    all.push(Term::Hold { joint, dof, target });
                }
            }
            if !asm.pulls.is_empty() {
                // A compromise between the drag and the joints, then the joints exactly.
                let mut pulled = all.clone();
                pulled.extend((0..asm.pulls.len()).map(Term::Pull));
                least_squares(
                    asm,
                    &pulled,
                    &free,
                    &stiffness,
                    &start,
                    &tracker,
                    &origin,
                    &mut placements,
                );
            }
            least_squares(
                asm,
                &all,
                &free,
                &stiffness,
                &start,
                &tracker,
                &origin,
                &mut placements,
            );
            let values = tracker.values(asm, &placements);
            let mut changed = false;
            for (i, j) in asm.joints.iter().enumerate() {
                for (k, l) in j.limits.iter().enumerate().take(j.kind.dofs().len()) {
                    let v = values[i][k];
                    let c = l.clamp(v);
                    if (c - v).abs() > 1e-9 && !active.contains_key(&(i, k)) {
                        active.insert((i, k), c);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        tracker.advance(asm, &placements);
    }

    // Report what does not hold.
    let tol = 1e-5 * scale;
    for (i, j) in asm.joints.iter().enumerate() {
        let mut r = Vec::new();
        residuals(
            asm,
            Term::Joint(i),
            &placements,
            &start,
            &tracker,
            &origin,
            &mut r,
        );
        if r.iter().any(|v| v.abs() > tol) {
            failed.insert(
                j.id,
                "the joint cannot be satisfied together with the other joints".into(),
            );
        }
    }
    for (g, group) in asm.groups.iter().enumerate() {
        for m in 1..group.members.len() {
            let mut r = Vec::new();
            residuals(
                asm,
                Term::Group(g, m),
                &placements,
                &start,
                &tracker,
                &origin,
                &mut r,
            );
            if r.iter().any(|v| v.abs() > tol) {
                failed.insert(group.id, "the rigid group is pulled apart by joints".into());
            }
        }
    }
    for (i, link) in asm.links.iter().enumerate() {
        let mut r = Vec::new();
        residuals(
            asm,
            Term::Link(i),
            &placements,
            &start,
            &tracker,
            &origin,
            &mut r,
        );
        if r.iter().any(|v| v.abs() > tol) {
            failed.insert(link.id, "the motion link cannot be kept".into());
        }
    }

    let values = tracker.values(asm, &placements);
    let mut at_limit = BTreeSet::new();
    for (i, j) in asm.joints.iter().enumerate() {
        for (k, l) in j.limits.iter().enumerate().take(j.kind.dofs().len()) {
            let v = values[i][k];
            if l.min.is_some_and(|m| (v - m).abs() < 1e-7)
                || l.max.is_some_and(|m| (v - m).abs() < 1e-7)
            {
                at_limit.insert((j.id, k));
            }
        }
    }
    Solution {
        values: asm
            .joints
            .iter()
            .zip(values)
            .map(|(j, v)| (j.id, v))
            .collect(),
        placements,
        failed,
        at_limit,
    }
}

/// The occurrences the solver may move: the last occurrence of every joint side and
/// group member, unless grounded.
fn free_occurrences(asm: &Assembly) -> Vec<OccurrenceId> {
    let mut set = BTreeSet::new();
    for j in &asm.joints {
        set.extend(j.one.last().copied());
        set.extend(j.two.last().copied());
    }
    for g in &asm.groups {
        for m in &g.members {
            set.extend(m.last().copied());
        }
    }
    for p in &asm.pulls {
        set.extend(p.path.last().copied());
    }
    set.into_iter()
        .filter(|o| !asm.grounded.contains(o) && asm.placements.contains_key(o))
        .collect()
}

/// How hard each free occurrence is to move: occurrences next to the ground (or, in a
/// mechanism with no ground, next to the first joint's component two) are stiffer than
/// those further out, so the far end of a chain moves first.
fn stiffness(asm: &Assembly, free: &[OccurrenceId], anchors: &BTreeSet<OccurrenceId>) -> Vec<f64> {
    // Nodes: occurrences (None = the root component). Edges: joints and groups.
    let node = |p: &[OccurrenceId]| p.last().copied();
    let mut edges: Vec<(Option<OccurrenceId>, Option<OccurrenceId>)> = asm
        .joints
        .iter()
        .map(|j| (node(&j.one), node(&j.two)))
        .collect();
    for g in &asm.groups {
        for m in &g.members[1..] {
            edges.push((node(&g.members[0]), node(m)));
        }
    }
    let is_free = |n: Option<OccurrenceId>| n.is_some_and(|o| free.contains(&o));
    let mut depth: BTreeMap<Option<OccurrenceId>, usize> = BTreeMap::new();
    for &(a, b) in &edges {
        for n in [a, b] {
            if !is_free(n) {
                depth.insert(n, 0);
            }
        }
    }
    let spread = |depth: &mut BTreeMap<Option<OccurrenceId>, usize>| loop {
        let mut grew = false;
        for &(a, b) in &edges {
            for (x, y) in [(a, b), (b, a)] {
                if let Some(&d) = depth.get(&x)
                    && depth.get(&y).is_none_or(|&e| e > d + 1)
                {
                    depth.insert(y, d + 1);
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    };
    spread(&mut depth);
    // Islands with nothing fixed: anchor them at component two of their first joint.
    for &(_, two) in &edges {
        if let std::collections::btree_map::Entry::Vacant(e) = depth.entry(two) {
            e.insert(0);
            spread(&mut depth);
        }
    }
    free.iter()
        .map(|o| {
            let d = depth.get(&Some(*o)).copied().unwrap_or(0);
            let s = 0.1_f64.powi(d.min(12) as i32);
            if anchors.contains(o) { s * 1e4 } else { s }
        })
        .collect()
}

/// Turn component one of a joint whose axes point more than a quarter turn apart onto
/// component two in one move; gradient steps cannot start from axes pointing opposite
/// ways.
fn snap_misaligned(
    asm: &Assembly,
    free: &[OccurrenceId],
    stiffness: &[f64],
    placements: &mut BTreeMap<OccurrenceId, Rigid3>,
) {
    let stiff = |o: Option<OccurrenceId>| {
        o.and_then(|o| free.iter().position(|f| *f == o))
            .map(|i| stiffness[i])
    };
    for j in &asm.joints {
        if matches!(j.kind, JointType::Ball) {
            continue;
        }
        let g = j.relative(placements);
        let z = g.rotation * Vector3::z();
        if z.z > 0.0 {
            continue;
        }
        // Move whichever side is free and softer; the snapped side lands with G = I.
        let (s1, s2) = (stiff(j.one.last().copied()), stiff(j.two.last().copied()));
        let move_one = match (s1, s2) {
            (Some(a), Some(b)) => a <= b,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => continue,
        };
        let (path, frame, target) = if move_one {
            let target = world(placements, &j.two) * j.two_frame;
            (&j.one, j.one_frame, target)
        } else {
            let target = world(placements, &j.one) * j.one_frame;
            (&j.two, j.two_frame, target)
        };
        let Some((&last, parents)) = path.split_last() else {
            continue;
        };
        // world(parents) · P · frame = target  ⇒  P = world(parents)⁻¹ · target · frame⁻¹
        let p = world(placements, parents).inverse() * target * frame.inverse();
        let before = world(placements, path);
        placements.insert(last, p);
        // Members of a rigid group with it go along.
        let motion = world(placements, path) * before.inverse();
        for g in &asm.groups {
            if !g.members.iter().any(|m| m == path) {
                continue;
            }
            for m in &g.members {
                let Some((&o, parents)) = m.split_last() else {
                    continue;
                };
                if m == path || !free.contains(&o) {
                    continue;
                }
                let w = motion * world(placements, m);
                let p = world(placements, parents).inverse() * w;
                placements.insert(o, p);
            }
        }
    }
}

/// Levenberg-Marquardt on `terms`, moving `free` occurrences.
#[allow(clippy::too_many_arguments)]
fn least_squares(
    asm: &Assembly,
    terms: &[Term],
    free: &[OccurrenceId],
    stiffness: &[f64],
    start: &BTreeMap<OccurrenceId, Rigid3>,
    tracker: &Tracker,
    origin: &[Vec<f64>],
    placements: &mut BTreeMap<OccurrenceId, Rigid3>,
) {
    if free.is_empty() || terms.is_empty() {
        return;
    }
    let scale = asm.scale;
    let mut layout = Vec::new();
    let mut m = 0;
    for t in terms {
        let mut buf = Vec::new();
        residuals(asm, *t, placements, start, tracker, origin, &mut buf);
        layout.push((m, buf.len(), term_occurrences(asm, *t)));
        m += buf.len();
    }
    let sys = System {
        asm,
        terms: terms.to_vec(),
        layout,
        free: free.to_vec(),
        stiffness: stiffness.to_vec(),
    };
    let n = 6 * sys.free.len();
    let tol = 1e-10 * scale;
    let mut r = vec![0.0; m];
    sys.eval(placements, start, tracker, origin, None, &mut r);
    let norm = |r: &[f64]| r.iter().map(|x| x * x).sum::<f64>();
    let mut cost = norm(&r);
    let mut lambda = 1e-12;
    let h = 1e-7 * scale;
    for _ in 0..200 {
        if r.iter().all(|v| v.abs() < tol) {
            break;
        }
        // Jacobian, columns scaled by 1/stiffness.
        let mut jac = DMatrix::<f64>::zeros(m, n);
        let mut rp = r.clone();
        for (k, &occ) in sys.free.iter().enumerate() {
            let base = placements[&occ];
            for c in 0..6 {
                let mut d = [0.0; 6];
                d[c] = h;
                placements.insert(occ, perturb(&base, &d, scale));
                rp.copy_from_slice(&r);
                sys.eval(placements, start, tracker, origin, Some(occ), &mut rp);
                for row in 0..m {
                    jac[(row, 6 * k + c)] = (rp[row] - r[row]) / h / sys.stiffness[k];
                }
            }
            placements.insert(occ, base);
        }
        let rv = DVector::from_column_slice(&r);
        let jtj = jac.transpose() * &jac;
        let g = jac.transpose() * rv;
        // Damping relative to the problem's own scale (Marquardt).
        let mean = (jtj.trace() / n as f64).max(1e-300);
        let mut accepted = false;
        for _ in 0..24 {
            let mut a = jtj.clone();
            for i in 0..n {
                a[(i, i)] += lambda * mean;
            }
            let Some(chol) = a.cholesky() else {
                lambda *= 10.0;
                continue;
            };
            let y = chol.solve(&(-&g));
            let mut steps: Vec<[f64; 6]> = (0..sys.free.len())
                .map(|k| std::array::from_fn(|c| y[6 * k + c] / sys.stiffness[k]))
                .collect();
            // Trust region: no occurrence turns more than half a radian or moves more
            // than half the assembly's size in one step (Gauss-Newton overshoots arcs).
            let biggest = steps
                .iter()
                .map(|d| {
                    let t = Vector3::new(d[0], d[1], d[2]).norm() / scale;
                    let r = Vector3::new(d[3], d[4], d[5]).norm() / scale;
                    t.max(r)
                })
                .fold(0.0_f64, f64::max);
            if biggest > 0.5 {
                let f = 0.5 / biggest;
                steps
                    .iter_mut()
                    .for_each(|d| d.iter_mut().for_each(|x| *x *= f));
            }
            let before: Vec<Rigid3> = sys.free.iter().map(|o| placements[o]).collect();
            for (k, &occ) in sys.free.iter().enumerate() {
                placements.insert(occ, perturb(&before[k], &steps[k], scale));
            }
            let mut r2 = vec![0.0; m];
            sys.eval(placements, start, tracker, origin, None, &mut r2);
            let c2 = norm(&r2);
            if c2 < cost {
                r = r2;
                cost = c2;
                lambda = (lambda / 10.0).max(1e-15);
                accepted = true;
                break;
            }
            for (k, &occ) in sys.free.iter().enumerate() {
                placements.insert(occ, before[k]);
            }
            lambda *= 10.0;
        }
        if !accepted {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI};

    fn occ(n: u64) -> OccurrenceId {
        OccurrenceId(n)
    }

    fn at(x: f64, y: f64, z: f64) -> Rigid3 {
        Rigid3::translation(x, y, z)
    }

    fn revolute(
        id: u64,
        one: u64,
        one_frame: Rigid3,
        two: Vec<u64>,
        two_frame: Rigid3,
    ) -> SolverJoint {
        SolverJoint {
            id: FeatureId(id),
            kind: JointType::Revolute,
            one: vec![occ(one)],
            one_frame: one_frame * joint_adjustment(true, 0.0, 0.0).inverse(),
            two: two.into_iter().map(occ).collect(),
            two_frame,
            limits: Vec::new(),
            locked: false,
        }
    }

    #[test]
    fn a_revolute_joint_pulls_component_one_onto_component_two_and_drives() {
        // Base grounded at the origin; arm floating off to the side. The arm's pivot is
        // at its local (0, 0, 0); the base's pivot at (10, 0, 0).
        let asm = Assembly {
            placements: BTreeMap::from([
                (occ(1), at(0.0, 0.0, 0.0)),
                (occ(2), at(50.0, 20.0, 5.0)),
            ]),
            grounded: BTreeSet::from([occ(1)]),
            joints: vec![revolute(
                10,
                2,
                at(0.0, 0.0, 0.0),
                vec![1],
                at(10.0, 0.0, 0.0),
            )],
            scale: 100.0,
            ..Assembly::default()
        };
        let s = solve(&asm, &Request::default());
        assert!(s.failed.is_empty(), "{:?}", s.failed);
        let arm = s.placements[&occ(2)];
        assert!((arm.translation.vector - Vector3::new(10.0, 0.0, 0.0)).norm() < 1e-6);
        assert_eq!(s.placements[&occ(1)], at(0.0, 0.0, 0.0));

        // Drive it a quarter turn, then 1.5 turns more: the angle follows past ±π.
        let mut asm2 = asm.clone();
        asm2.placements = s.placements.clone();
        let s2 = solve(
            &asm2,
            &Request {
                drives: vec![Drive {
                    joint: FeatureId(10),
                    dof: 0,
                    delta: FRAC_PI_2,
                }],
                ..Request::default()
            },
        );
        assert!((s2.values[&FeatureId(10)][0] - FRAC_PI_2).abs() < 1e-6);
        let x = s2.placements[&occ(2)].rotation * Vector3::x();
        assert!((x - Vector3::y()).norm() < 1e-6);
        asm2.placements = s2.placements;
        let s3 = solve(
            &asm2,
            &Request {
                drives: vec![Drive {
                    joint: FeatureId(10),
                    dof: 0,
                    delta: 3.0 * PI,
                }],
                ..Request::default()
            },
        );
        assert!((s3.values[&FeatureId(10)][0] - (FRAC_PI_2 + 3.0 * PI)).abs() < 1e-6);
        assert!(
            (s3.placements[&occ(2)].translation.vector - Vector3::new(10.0, 0.0, 0.0)).norm()
                < 1e-6
        );
    }

    #[test]
    fn limits_stop_a_drive_and_locks_hold() {
        let mut j = revolute(10, 2, at(0.0, 0.0, 0.0), vec![1], at(0.0, 0.0, 0.0));
        j.limits = vec![DofLimits {
            min: Some(-0.5),
            max: Some(1.0),
            rest: None,
        }];
        let asm = Assembly {
            placements: BTreeMap::from([
                (occ(1), Rigid3::identity()),
                (occ(2), Rigid3::identity()),
            ]),
            grounded: BTreeSet::from([occ(1)]),
            joints: vec![j],
            scale: 50.0,
            ..Assembly::default()
        };
        let s = solve(
            &asm,
            &Request {
                drives: vec![Drive {
                    joint: FeatureId(10),
                    dof: 0,
                    delta: 2.0,
                }],
                ..Request::default()
            },
        );
        assert!((s.values[&FeatureId(10)][0] - 1.0).abs() < 1e-6);
        assert!(s.at_limit.contains(&(FeatureId(10), 0)));

        let mut locked = asm.clone();
        locked.joints[0].locked = true;
        let s = solve(
            &locked,
            &Request {
                drives: vec![Drive {
                    joint: FeatureId(10),
                    dof: 0,
                    delta: 0.5,
                }],
                ..Request::default()
            },
        );
        assert!(s.values[&FeatureId(10)][0].abs() < 1e-9);
    }

    #[test]
    fn a_motion_link_turns_the_second_gear() {
        // Two gears on revolute joints to the ground, linked 2:1 the other way.
        let asm = Assembly {
            placements: BTreeMap::from([
                (occ(1), Rigid3::identity()),
                (occ(2), at(0.0, 0.0, 0.0)),
                (occ(3), at(30.0, 0.0, 0.0)),
            ]),
            grounded: BTreeSet::from([occ(1)]),
            joints: vec![
                revolute(10, 2, Rigid3::identity(), vec![1], Rigid3::identity()),
                revolute(11, 3, Rigid3::identity(), vec![1], at(30.0, 0.0, 0.0)),
            ],
            links: vec![SolverLink {
                id: FeatureId(12),
                first: (FeatureId(10), 0),
                second: (FeatureId(11), 0),
                ratio: -0.5,
            }],
            scale: 60.0,
            ..Assembly::default()
        };
        let s = solve(
            &asm,
            &Request {
                drives: vec![Drive {
                    joint: FeatureId(10),
                    dof: 0,
                    delta: 3.0 * PI,
                }],
                ..Request::default()
            },
        );
        assert!(s.failed.is_empty(), "{:?}", s.failed);
        assert!((s.values[&FeatureId(10)][0] - 3.0 * PI).abs() < 1e-6);
        assert!((s.values[&FeatureId(11)][0] + 1.5 * PI).abs() < 1e-6);
    }

    #[test]
    fn a_four_bar_linkage_closes_and_moves() {
        // Ground link from (0,0) to (40,0); crank 10 long at the left pivot, rocker 30
        // long at the right; coupler 35 long. Pivots are revolute about Z. Each link's
        // local frame: pivot at its origin, other end along +X.
        let crank = 2;
        let coupler = 3;
        let rocker = 4;
        let pin = |id, one: u64, one_x: f64, two: u64, two_x: f64| {
            revolute(id, one, at(one_x, 0.0, 0.0), vec![two], at(two_x, 0.0, 0.0))
        };
        let asm = Assembly {
            placements: BTreeMap::from([
                (occ(1), Rigid3::identity()),
                (occ(crank), at(0.0, 0.0, 0.0)),
                (occ(coupler), at(10.0, 0.0, 0.0)),
                (occ(rocker), at(40.0, 0.0, 0.0)),
            ]),
            grounded: BTreeSet::from([occ(1)]),
            joints: vec![
                pin(10, crank, 0.0, 1, 0.0),
                pin(11, coupler, 0.0, crank, 10.0),
                pin(12, rocker, 0.0, 1, 40.0),
                pin(13, coupler, 35.0, rocker, 30.0),
            ],
            scale: 50.0,
            ..Assembly::default()
        };
        let s = solve(&asm, &Request::default());
        assert!(s.failed.is_empty(), "{:?}", s.failed);
        let ends = |s: &Solution| {
            let c = s.placements[&occ(coupler)];
            let r = s.placements[&occ(rocker)];
            (
                (c * c360_core_math::Point3::new(35.0, 0.0, 0.0)),
                (r * c360_core_math::Point3::new(30.0, 0.0, 0.0)),
            )
        };
        let (a, b) = ends(&s);
        assert!((a - b).norm() < 1e-6);
        let crank0 = s.values[&FeatureId(10)][0];

        let mut asm2 = asm.clone();
        asm2.placements = s.placements.clone();
        let s2 = solve(
            &asm2,
            &Request {
                drives: vec![Drive {
                    joint: FeatureId(10),
                    dof: 0,
                    delta: 1.0,
                }],
                ..Request::default()
            },
        );
        assert!(s2.failed.is_empty(), "{:?}", s2.failed);
        assert!((s2.values[&FeatureId(10)][0] - crank0 - 1.0).abs() < 1e-6);
        let (a, b) = ends(&s2);
        assert!((a - b).norm() < 1e-6);
        // Lengths hold: the rocker tip is 30 from its pivot, the crank tip 10 from its.
        let r = s2.placements[&occ(rocker)];
        assert!((r.translation.vector - Vector3::new(40.0, 0.0, 0.0)).norm() < 1e-6);
        assert_eq!(s2.placements[&occ(1)], Rigid3::identity());
    }

    #[test]
    fn opposed_axes_snap_and_rigid_groups_hold() {
        // Component one points its joint axis the wrong way: the snap turns it over.
        let mut j = revolute(10, 2, Rigid3::identity(), vec![1], Rigid3::identity());
        j.kind = JointType::Rigid;
        let asm = Assembly {
            placements: BTreeMap::from([
                (occ(1), Rigid3::identity()),
                (
                    occ(2),
                    Rigid3::from_parts(
                        Translation3::new(5.0, 5.0, 5.0),
                        UnitQuaternion::from_axis_angle(&Vector3::x_axis(), 3.0),
                    ),
                ),
                (occ(3), at(7.0, 5.0, 5.0)),
            ]),
            grounded: BTreeSet::from([occ(1)]),
            joints: vec![j],
            groups: vec![SolverGroup {
                id: FeatureId(20),
                members: vec![vec![occ(2)], vec![occ(3)]],
            }],
            scale: 10.0,
            ..Assembly::default()
        };
        let s = solve(&asm, &Request::default());
        assert!(s.failed.is_empty(), "{:?}", s.failed);
        let two = s.placements[&occ(2)];
        let three = s.placements[&occ(3)];
        // The group kept 3 where it was relative to 2.
        let rel_before = asm.placements[&occ(2)].inverse() * asm.placements[&occ(3)];
        let rel_after = two.inverse() * three;
        assert!(distance(&rel_before, &rel_after, 10.0) < 1e-6);
        // And the rigid joint (made flipped, so axes align) seats 2 on 1.
        let z = two.rotation * Vector3::z();
        assert!((z - Vector3::z()).norm() < 1e-6, "{z:?}");
    }

    #[test]
    fn dragging_a_crank_turns_it_about_its_pivot() {
        // A 10 mm arm on a revolute joint at the origin, dragged by its tip toward +Y.
        let asm = Assembly {
            placements: BTreeMap::from([
                (occ(1), Rigid3::identity()),
                (occ(2), Rigid3::identity()),
            ]),
            grounded: BTreeSet::from([occ(1)]),
            joints: vec![revolute(
                10,
                2,
                Rigid3::identity(),
                vec![1],
                Rigid3::identity(),
            )],
            scale: 20.0,
            ..Assembly::default()
        };
        let s = solve(
            &asm,
            &Request {
                pulls: vec![Pull {
                    path: vec![occ(2)],
                    point: c360_core_math::Point3::new(10.0, 0.0, 0.0),
                    target: c360_core_math::Point3::new(0.0, 30.0, 0.0),
                }],
                ..Request::default()
            },
        );
        assert!(s.failed.is_empty(), "{:?}", s.failed);
        // The joint holds exactly and the arm points at the target.
        let p = s.placements[&occ(2)];
        assert!(p.translation.vector.norm() < 1e-7);
        assert!(
            (s.values[&FeatureId(10)][0] - FRAC_PI_2).abs() < 1e-3,
            "{:?}",
            s.values
        );
    }

    #[test]
    fn nested_occurrences_compose() {
        // Occurrence 3 lives inside 2 (offset 10 in x). A slider moves 3 along world Y
        // relative to the grounded root.
        let j = SolverJoint {
            id: FeatureId(10),
            kind: JointType::Slider,
            one: vec![occ(2), occ(3)],
            one_frame: Rigid3::identity() * joint_adjustment(false, 0.0, 0.0).inverse(),
            two: vec![],
            two_frame: Rigid3::from_parts(
                Translation3::new(0.0, 0.0, 0.0),
                UnitQuaternion::from_axis_angle(&Vector3::x_axis(), -FRAC_PI_2),
            ),
            limits: Vec::new(),
            locked: false,
        };
        let asm = Assembly {
            placements: BTreeMap::from([(occ(2), at(10.0, 0.0, 0.0)), (occ(3), at(1.0, 2.0, 3.0))]),
            joints: vec![j],
            scale: 20.0,
            ..Assembly::default()
        };
        let s = solve(&asm, &Request::default());
        assert!(s.failed.is_empty(), "{:?}", s.failed);
        // Occurrence 2 is not named by a joint, so it stays; 3 lands on the world Y axis.
        assert_eq!(s.placements[&occ(2)], at(10.0, 0.0, 0.0));
        let w = s.placements[&occ(2)] * s.placements[&occ(3)];
        assert!(w.translation.vector.x.abs() < 1e-6 && w.translation.vector.z.abs() < 1e-6);
    }
}
