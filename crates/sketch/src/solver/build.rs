//! Translating a [`Sketch`] into a numeric system: parameters, substitutions and equations.
//!
//! Every point contributes two raw parameters (x, y); circles add their radius and ellipses
//! their two semi-axes and rotation. Constraints that only say "this parameter equals that
//! parameter" (coincident points, horizontal/vertical, concentric, equal circles) are not
//! turned into equations when solving: their parameters are merged with a union–find, as
//! SolveSpace does, which shrinks the system. Every merged class that is not fixed becomes one
//! solver variable.
//!
//! For analysis the same sketch is built a second time without substitution, so every
//! constraint (substitutions included) contributes rows in creation order and rank analysis
//! can blame the newest constraint of a dependent set.

use super::residual::{End, EqKind, Round, RoundTangency, wrap_angle};
use super::{SkipReason, SolveRequest, SolverConfig};
use crate::constraint::{Constraint, ConstraintId, Dimension};
use crate::entity::{EntityId, EntityKind};
use crate::sketch::Sketch;

/// Where an equation input comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Slot {
    /// Solver variable index.
    Var(u32),
    /// A fixed value.
    Const(f64),
}

/// One scalar equation of the system.
#[derive(Debug, Clone)]
pub(crate) struct Equation {
    /// The constraint it came from; `None` for an entity's internal equation (arc radius).
    pub constraint: Option<ConstraintId>,
    pub kind: EqKind,
    pub slots: Vec<Slot>,
}

impl Equation {
    /// The residual tolerance of this equation at `x`: `base`, or a few ulps of its largest
    /// input when that is larger. Far from the origin a coordinate's rounding error exceeds
    /// any fixed absolute tolerance.
    pub fn tolerance(&self, base: f64, x: &[f64]) -> f64 {
        let magnitude = self.slots.iter().fold(0.0f64, |m, s| match *s {
            Slot::Var(v) => m.max(x[v as usize].abs()),
            Slot::Const(c) => m.max(c.abs()),
        });
        base.max(ulps(magnitude))
    }
}

/// A few ulps of `magnitude`: the rounding noise of arithmetic on values that large.
pub(crate) fn ulps(magnitude: f64) -> f64 {
    16.0 * f64::EPSILON * magnitude
}

/// How a system is built.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Mode<'a> {
    /// For solving: substitutions merge parameters; dragged points move to their targets.
    Solve,
    /// For analysis at the given raw parameter values: no substitution, no drag.
    Analyze(&'a [f64]),
}

/// Per-constraint bookkeeping of rows whose inputs are all fixed.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ConstantRows {
    /// Rows emitted for the constraint, including constant ones.
    pub total: u32,
    /// Constant rows that hold.
    pub holding: u32,
    /// Whether a constant row (or a parameter merge) contradicts fixed values.
    pub violated: bool,
}

/// The numeric system for one solve.
#[derive(Debug)]
pub(crate) struct System {
    /// Per raw parameter: which entity owns it and which of its scalars it is.
    raw_owner: Vec<(EntityId, u8)>,
    /// Per raw parameter: its class.
    raw_class: Vec<u32>,
    /// Per raw parameter: whether it is fixed (never written back, even when merged with a
    /// tolerance-close fixed value).
    raw_fixed: Vec<bool>,
    /// Per class: the solver variable, or `None` when fixed.
    class_var: Vec<Option<u32>>,
    /// Per class: the starting (or fixed) value.
    class_value: Vec<f64>,
    /// First raw parameter of each entity (`u32::MAX` if it has none).
    entity_first: Vec<u32>,
    /// Current variable values.
    pub vars: Vec<f64>,
    /// Per variable: step weight in the minimum-norm update (smaller = moves less).
    pub weights: Vec<f64>,
    pub equations: Vec<Equation>,
    /// Per constraint index: row counts for redundancy and conflict classification.
    pub rows: Vec<ConstantRows>,
    /// Constraints that could not be applied.
    pub skipped: Vec<(ConstraintId, SkipReason)>,
    /// Fixed entities whose own geometry is inconsistent (an arc whose end is off its
    /// circle), so they can never be satisfied.
    pub inconsistent: Vec<EntityId>,
    /// Final residual of each equation, filled by the iteration.
    pub residuals: Vec<f64>,
    /// Per variable: whether its component ran out of iterations, as opposed to converging
    /// or stopping at a point where no step reduced the residual (a least-squares minimum).
    pub exhausted: Vec<bool>,
    /// The configured residual tolerance (see [`Equation::tolerance`]).
    pub tolerance: f64,
    /// Per variable: `Some(0)` / `Some(1)` when it is a point's x / y coordinate.
    var_axis: Vec<Option<u8>>,
}

impl System {
    /// Number of solver variables.
    pub fn var_count(&self) -> usize {
        self.vars.len()
    }

    /// Whether any constraint contradicts fixed geometry before solving.
    pub fn has_fixed_conflict(&self) -> bool {
        self.rows.iter().any(|r| r.violated)
    }

    /// The current value of every raw parameter.
    pub fn raw_values(&self) -> Vec<f64> {
        self.raw_class
            .iter()
            .map(|&class| match self.class_var[class as usize] {
                Some(var) => self.vars[var as usize],
                None => self.class_value[class as usize],
            })
            .collect()
    }

    /// Bounding-box diagonal (at least 1) of the point coordinates among `vars`: the size of
    /// that part of the sketch, for scale-relative tests. Independent of how far it is from
    /// the origin or how large unrelated geometry is.
    pub fn extent(&self, vars: impl IntoIterator<Item = u32>) -> f64 {
        let mut b = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for v in vars {
            if let Some(axis) = self.var_axis[v as usize] {
                let (axis, x) = (axis as usize, self.vars[v as usize]);
                b[axis] = b[axis].min(x);
                b[axis + 2] = b[axis + 2].max(x);
            }
        }
        let w = |lo: f64, hi: f64| if hi >= lo { hi - lo } else { 0.0 };
        w(b[0], b[2]).hypot(w(b[1], b[3])).max(1.0)
    }

    /// Per raw parameter: the flag of its variable (`false` for fixed parameters).
    pub fn raw_flags(&self, var_flags: &[bool]) -> Vec<bool> {
        self.raw_class
            .iter()
            .map(|&class| self.class_var[class as usize].is_some_and(|v| var_flags[v as usize]))
            .collect()
    }

    /// Per variable: whether any raw parameter merged into it has its flag set.
    pub fn var_flags(&self, raw_flags: &[bool]) -> Vec<bool> {
        let mut out = vec![false; self.vars.len()];
        for (&class, &flag) in self.raw_class.iter().zip(raw_flags) {
            if let Some(v) = self.class_var[class as usize] {
                out[v as usize] |= flag;
            }
        }
        out
    }

    /// The variables of an entity's own parameters and of its defining points.
    pub fn entity_vars(&self, sketch: &Sketch, id: EntityId) -> Vec<u32> {
        let mut raws: Vec<u32> = own_raws(sketch, &self.entity_first, id).collect();
        if let Some(e) = sketch.entity(id) {
            for p in e.kind.defining_points() {
                raws.extend(own_raws(sketch, &self.entity_first, p));
            }
        }
        raws.into_iter()
            .filter_map(|r| self.class_var[self.raw_class[r as usize] as usize])
            .collect()
    }

    /// Copy the solved values back into the sketch.
    pub fn write_back(&self, sketch: &mut Sketch) {
        let values = self.raw_values();
        for ((&(id, which), v), &fixed) in self.raw_owner.iter().zip(values).zip(&self.raw_fixed) {
            if fixed {
                continue;
            }
            let Some(e) = sketch.entity_mut(id) else {
                continue;
            };
            match (&mut e.kind, which) {
                (EntityKind::Point { position }, 0) => position.x = v,
                (EntityKind::Point { position }, 1) => position.y = v,
                (EntityKind::Circle { radius, .. }, 0) => *radius = v,
                (EntityKind::Ellipse { major_radius, .. }, 0) => *major_radius = v,
                (EntityKind::Ellipse { minor_radius, .. }, 1) => *minor_radius = v,
                (EntityKind::Ellipse { rotation, .. }, 2) => *rotation = v,
                _ => {}
            }
        }
    }
}

/// The raw scalars an entity owns itself (not those of its defining points).
fn own_values(kind: &EntityKind) -> Vec<f64> {
    match kind {
        EntityKind::Point { position } => vec![position.x, position.y],
        EntityKind::Circle { radius, .. } => vec![*radius],
        EntityKind::Ellipse {
            major_radius,
            minor_radius,
            rotation,
            ..
        } => vec![*major_radius, *minor_radius, *rotation],
        EntityKind::Line { .. } | EntityKind::Arc { .. } | EntityKind::Spline { .. } => Vec::new(),
    }
}

/// Number of raw scalars an entity owns (the length of [`own_values`]).
fn own_count(kind: &EntityKind) -> u32 {
    match kind {
        EntityKind::Point { .. } => 2,
        EntityKind::Circle { .. } => 1,
        EntityKind::Ellipse { .. } => 3,
        EntityKind::Line { .. } | EntityKind::Arc { .. } | EntityKind::Spline { .. } => 0,
    }
}

/// Raw parameter indices an entity owns.
fn own_raws(sketch: &Sketch, entity_first: &[u32], id: EntityId) -> std::ops::Range<u32> {
    let first = entity_first.get(id.index()).copied().unwrap_or(u32::MAX);
    match sketch.entity(id) {
        Some(e) if first != u32::MAX => first..first + own_count(&e.kind),
        _ => 0..0,
    }
}

struct Dsu {
    parent: Vec<u32>,
    fixed: Vec<Option<f64>>,
}

impl Dsu {
    fn find(&mut self, mut a: u32) -> u32 {
        while self.parent[a as usize] != a {
            let p = self.parent[a as usize];
            self.parent[a as usize] = self.parent[p as usize];
            a = p;
        }
        a
    }
}

/// Builder state shared by the two passes.
struct Builder<'a> {
    sketch: &'a Sketch,
    request: &'a SolveRequest<'a>,
    /// Largest residual of a fixed-only equation (or difference of two fixed values) that
    /// still counts as holding.
    fixed_tolerance: f64,
    substitute: bool,
    /// Union–find of raw parameters over substitution constraints. Always built (tangency
    /// needs to know which endpoints coincide); only defines variables when substituting.
    dsu: Dsu,
    sys: System,
    /// Per entity index: the entity exists and every point it references is a live point.
    valid: Vec<bool>,
}

/// Build the system for `sketch`.
pub(crate) fn build(
    sketch: &Sketch,
    request: &SolveRequest<'_>,
    config: &SolverConfig,
    mode: Mode<'_>,
) -> System {
    let mut raw_owner = Vec::new();
    let mut raw_values = Vec::new();
    let mut entity_first = vec![u32::MAX; sketch.entity_capacity()];
    for (id, e) in sketch.entities() {
        let vals = own_values(&e.kind);
        if !vals.is_empty() {
            entity_first[id.index()] = raw_values.len() as u32;
        }
        for (i, v) in vals.into_iter().enumerate() {
            raw_owner.push((id, i as u8));
            raw_values.push(v);
        }
    }
    if let Mode::Analyze(values) = mode {
        raw_values.copy_from_slice(values);
    }
    let n_raw = raw_values.len();

    // `Sketch::entity_mut` allows edits that leave dangling or wrong-kind references; such
    // entities, and constraints on them, are skipped instead of trusted.
    let mut valid = vec![false; sketch.entity_capacity()];
    for (id, e) in sketch.entities() {
        let points = e.kind.defining_points();
        let spline_ok = !matches!(e.kind, EntityKind::Spline { .. }) || points.len() >= 2;
        valid[id.index()] = spline_ok
            && points
                .iter()
                .all(|p| sketch.entity(*p).is_some_and(|q| q.kind.is_point()));
    }

    // Fixed parameters: a fixed entity pins its own scalars and its defining points.
    let mut fixed = vec![false; n_raw];
    for (id, e) in sketch.entities() {
        if e.fixed {
            let pinned = std::iter::once(id).chain(e.kind.defining_points());
            for r in pinned.flat_map(|p| own_raws(sketch, &entity_first, p)) {
                fixed[r as usize] = true;
            }
        }
    }

    // Dragged points take their target values and resist moving.
    let mut dragged = vec![false; n_raw];
    if let Mode::Solve = mode {
        for &(id, target) in request.drag {
            if !sketch.entity(id).is_some_and(|e| e.kind.is_point()) {
                continue;
            }
            let r = own_raws(sketch, &entity_first, id);
            if fixed[r.start as usize] {
                continue;
            }
            for (raw, v) in r.zip([target.x, target.y]) {
                raw_values[raw as usize] = v;
                dragged[raw as usize] = true;
            }
        }
    }

    let mut b = Builder {
        sketch,
        request,
        fixed_tolerance: config.tolerance.max(1e-9),
        substitute: matches!(mode, Mode::Solve),
        dsu: Dsu {
            parent: (0..n_raw as u32).collect(),
            fixed: (0..n_raw)
                .map(|r| fixed[r].then_some(raw_values[r]))
                .collect(),
        },
        sys: System {
            raw_owner,
            raw_class: Vec::new(),
            raw_fixed: Vec::new(),
            class_var: Vec::new(),
            class_value: Vec::new(),
            entity_first,
            vars: Vec::new(),
            weights: Vec::new(),
            equations: Vec::new(),
            rows: vec![ConstantRows::default(); sketch.constraint_capacity()],
            skipped: Vec::new(),
            inconsistent: Vec::new(),
            residuals: Vec::new(),
            exhausted: Vec::new(),
            tolerance: config.tolerance,
            var_axis: Vec::new(),
        },
        valid,
    };
    // Per constraint: whether it can be applied, and its parameter pairs if it is a pure
    // substitution.
    type Prepared<'c> = (ConstraintId, &'c Constraint, bool, Option<Vec<(u32, u32)>>);
    let constraints: Vec<Prepared<'_>> = sketch
        .constraints()
        .map(|(cid, c)| {
            let ok = b.applicable(c);
            let pairs = if ok { b.substitution_pairs(c) } else { None };
            (cid, c, ok, pairs)
        })
        .collect();

    // Pass 1: substitutions.
    for (cid, _, _, pairs) in &constraints {
        for &(x, y) in pairs.iter().flatten() {
            b.merge(*cid, x, y);
        }
    }

    // Classes and variables. A class's starting value is its fixed value, else the mean of
    // its dragged members, else the mean of all members. Without substitution every raw
    // parameter is its own class.
    let mut class_of_root = vec![u32::MAX; n_raw];
    // (sum, count, dragged sum, dragged count, fixed value)
    let mut sums: Vec<(f64, u32, f64, u32, Option<f64>)> = Vec::new();
    let mut raw_class = vec![0u32; n_raw];
    // Per class: its first raw parameter.
    let mut representative: Vec<u32> = Vec::new();
    for r in 0..n_raw {
        let root = if b.substitute {
            b.dsu.find(r as u32) as usize
        } else {
            r
        };
        if class_of_root[root] == u32::MAX {
            class_of_root[root] = sums.len() as u32;
            representative.push(r as u32);
            let fixed_value = if b.substitute {
                b.dsu.fixed[root]
            } else {
                fixed[r].then_some(raw_values[r])
            };
            sums.push((0.0, 0, 0.0, 0, fixed_value));
        }
        let c = class_of_root[root];
        raw_class[r] = c;
        let s = &mut sums[c as usize];
        s.0 += raw_values[r];
        s.1 += 1;
        if dragged[r] {
            s.2 += raw_values[r];
            s.3 += 1;
        }
    }
    for (c, &(sum, count, dsum, dcount, fixed_value)) in sums.iter().enumerate() {
        let value = match fixed_value {
            Some(v) => v,
            None if dcount > 0 => dsum / f64::from(dcount),
            None => sum / f64::from(count),
        };
        b.sys.class_value.push(value);
        if fixed_value.is_some() {
            b.sys.class_var.push(None);
        } else {
            b.sys.class_var.push(Some(b.sys.vars.len() as u32));
            b.sys.vars.push(value);
            let (owner, which) = b.sys.raw_owner[representative[c] as usize];
            let is_point = sketch.entity(owner).is_some_and(|e| e.kind.is_point());
            b.sys.var_axis.push(is_point.then_some(which));
            b.sys
                .weights
                .push(if dcount > 0 { config.drag_weight } else { 1.0 });
        }
    }
    b.sys.raw_class = raw_class;
    b.sys.raw_fixed = fixed;

    // Pass 2: equations. Internal arc equations first, so rank analysis blames constraints.
    for (id, e) in sketch.entities() {
        if let EntityKind::Arc { center, start, end } = e.kind
            && b.valid[id.index()]
        {
            let raws = [b.point(end), b.point(center), b.point(start)].concat();
            if !b.push(None, EqKind::OnRound(Round::Arc), &raws) {
                b.sys.inconsistent.push(id);
            }
        }
    }
    for (cid, c, ok, pairs) in &constraints {
        let cid = *cid;
        let result = if !ok {
            Err(SkipReason::InvalidReference)
        } else if let Some(pairs) = pairs {
            if !b.substitute {
                for &(x, y) in pairs {
                    b.push(Some(cid), EqKind::Diff { target: 0.0 }, &[x, y]);
                }
            }
            Ok(())
        } else {
            b.equations(cid, c)
        };
        if let Err(reason) = result {
            b.sys.skipped.push((cid, reason));
        }
    }
    b.sys
}

impl Builder<'_> {
    fn kind(&self, id: EntityId) -> Option<&EntityKind> {
        self.sketch.entity(id).map(|e| &e.kind)
    }

    /// Raw x/y of a point entity. Only called for points of applicable constraints and
    /// valid entities, which `applicable` and `valid` have checked.
    fn point(&self, id: EntityId) -> [u32; 2] {
        debug_assert!(self.is_point(id), "{id:?} is not a point");
        let f = self.sys.entity_first[id.index()];
        [f, f + 1]
    }

    fn first(&self, id: EntityId) -> u32 {
        self.sys.entity_first[id.index()]
    }

    /// Merge two raw parameters for constraint `cid`, unless that contradicts fixed values.
    fn merge(&mut self, cid: ConstraintId, a: u32, b: u32) {
        let (ra, rb) = (self.dsu.find(a), self.dsu.find(b));
        if ra == rb {
            return;
        }
        let (fa, fb) = (self.dsu.fixed[ra as usize], self.dsu.fixed[rb as usize]);
        if let (Some(x), Some(y)) = (fa, fb)
            && (x - y).abs() > self.fixed_tolerance.max(ulps(x.abs().max(y.abs())))
        {
            // Left unmerged so the solve can proceed; the analysis build reports it.
            self.sys.rows[cid.index()].violated = true;
            return;
        }
        self.dsu.parent[rb as usize] = ra;
        self.dsu.fixed[ra as usize] = fa.or(fb);
    }

    /// Whether a constraint's entities are all valid and of supported kinds.
    fn applicable(&self, c: &Constraint) -> bool {
        c.entities()
            .iter()
            .all(|e| self.valid.get(e.index()).copied().unwrap_or(false))
            && self.sketch.validate(c).is_ok()
    }

    /// The raw parameter pairs a pure-substitution constraint equates, or `None` if the
    /// constraint is not a substitution.
    fn substitution_pairs(&self, c: &Constraint) -> Option<Vec<(u32, u32)>> {
        use Constraint::*;
        let coords = |pa: [u32; 2], pb: [u32; 2]| vec![(pa[0], pb[0]), (pa[1], pb[1])];
        match c {
            Coincident(a, b) if self.is_point(*a) && self.is_point(*b) => {
                Some(coords(self.point(*a), self.point(*b)))
            }
            Horizontal(l) => self.line(*l).map(|v| vec![(v[1], v[3])]),
            Vertical(l) => self.line(*l).map(|v| vec![(v[0], v[2])]),
            HorizontalPoints(a, b) => Some(vec![(self.point(*a)[1], self.point(*b)[1])]),
            VerticalPoints(a, b) => Some(vec![(self.point(*a)[0], self.point(*b)[0])]),
            Concentric(a, b) => {
                let (ca, cb) = (self.center(*a)?, self.center(*b)?);
                Some(coords(self.point(ca), self.point(cb)))
            }
            Equal(a, b) => match (self.kind(*a)?, self.kind(*b)?) {
                (EntityKind::Circle { .. }, EntityKind::Circle { .. }) => {
                    Some(vec![(self.first(*a), self.first(*b))])
                }
                (EntityKind::Ellipse { .. }, EntityKind::Ellipse { .. }) => {
                    let (ra, rb) = (self.first(*a), self.first(*b));
                    Some(vec![(ra, rb), (ra + 1, rb + 1)])
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn is_point(&self, id: EntityId) -> bool {
        matches!(self.kind(id), Some(EntityKind::Point { .. }))
    }

    fn center(&self, id: EntityId) -> Option<EntityId> {
        match self.kind(id)? {
            EntityKind::Circle { center, .. }
            | EntityKind::Arc { center, .. }
            | EntityKind::Ellipse { center, .. } => Some(*center),
            _ => None,
        }
    }

    // ----- slot helpers -----------------------------------------------------------------

    /// Current value of a raw parameter (its class value).
    fn value(&self, raw: u32) -> f64 {
        self.sys.class_value[self.sys.raw_class[raw as usize] as usize]
    }

    fn values(&self, raws: &[u32]) -> Vec<f64> {
        raws.iter().map(|&r| self.value(r)).collect()
    }

    fn eval(&self, kind: &EqKind, raws: &[u32]) -> f64 {
        kind.eval(&self.values(raws))
    }

    /// Add an equation. Returns `false` if every input is fixed and the equation is violated.
    fn push(&mut self, constraint: Option<ConstraintId>, kind: EqKind, raws: &[u32]) -> bool {
        debug_assert_eq!(kind.arity(), raws.len(), "{kind:?}");
        let slots: Vec<Slot> = raws
            .iter()
            .map(|&r| {
                let class = self.sys.raw_class[r as usize] as usize;
                match self.sys.class_var[class] {
                    Some(v) => Slot::Var(v),
                    None => Slot::Const(self.sys.class_value[class]),
                }
            })
            .collect();
        if let Some(cid) = constraint {
            self.sys.rows[cid.index()].total += 1;
        }
        if slots.iter().all(|s| matches!(s, Slot::Const(_))) {
            // Nothing can move: the equation either already holds or contradicts fixed geometry.
            let magnitude = slots.iter().fold(0.0f64, |m, s| match s {
                Slot::Const(c) => m.max(c.abs()),
                Slot::Var(_) => m,
            });
            let holds = self.eval(&kind, raws).abs() <= self.fixed_tolerance.max(ulps(magnitude));
            if let Some(cid) = constraint {
                let rows = &mut self.sys.rows[cid.index()];
                if holds {
                    rows.holding += 1;
                } else {
                    rows.violated = true;
                }
            }
            return holds;
        }
        self.sys.equations.push(Equation {
            constraint,
            kind,
            slots,
        });
        true
    }

    fn line(&self, id: EntityId) -> Option<Vec<u32>> {
        match self.kind(id)? {
            EntityKind::Line { start, end } => {
                let mut v = self.point(*start).to_vec();
                v.extend(self.point(*end));
                Some(v)
            }
            _ => None,
        }
    }

    fn round(&self, id: EntityId) -> Option<(Round, Vec<u32>)> {
        match self.kind(id)? {
            EntityKind::Circle { center, .. } => {
                let mut v = self.point(*center).to_vec();
                v.push(self.first(id));
                Some((Round::Circle, v))
            }
            EntityKind::Arc { center, start, .. } => {
                let mut v = self.point(*center).to_vec();
                v.extend(self.point(*start));
                Some((Round::Arc, v))
            }
            _ => None,
        }
    }

    fn ellipse(&self, id: EntityId) -> Option<Vec<u32>> {
        match self.kind(id)? {
            EntityKind::Ellipse { center, .. } => {
                let f = self.first(id);
                let mut v = self.point(*center).to_vec();
                v.extend([f, f + 1, f + 2]);
                Some(v)
            }
            _ => None,
        }
    }

    /// The endpoints of an open curve: `(point, at_end)`.
    fn endpoints(&self, id: EntityId) -> Vec<(EntityId, bool)> {
        match self.kind(id) {
            Some(EntityKind::Line { start, end }) | Some(EntityKind::Arc { start, end, .. }) => {
                vec![(*start, false), (*end, true)]
            }
            Some(EntityKind::Spline { control_points, .. }) => vec![
                (control_points[0], false),
                (
                    *control_points.last().expect("splines have >= 2 points"),
                    true,
                ),
            ],
            _ => Vec::new(),
        }
    }

    fn end(&self, id: EntityId, at_end: bool) -> Option<(End, Vec<u32>)> {
        match self.kind(id)? {
            EntityKind::Line { .. } => Some((End::Line { at_end }, self.line(id)?)),
            EntityKind::Arc { center, start, end } => {
                let mut v = self.point(*center).to_vec();
                v.extend(self.point(*start));
                v.extend(self.point(*end));
                Some((End::Arc { at_end }, v))
            }
            EntityKind::Spline {
                control_points,
                degree,
            } => {
                // The end frame depends only on the (up to) three control points at that end,
                // listed from the joint inward.
                let k = control_points.len().min(3);
                let near: Vec<EntityId> = if at_end {
                    control_points.iter().rev().take(k).copied().collect()
                } else {
                    control_points[..k].to_vec()
                };
                let v = near.iter().flat_map(|p| self.point(*p)).collect();
                Some((
                    End::Spline {
                        n: control_points.len(),
                        degree: *degree,
                    },
                    v,
                ))
            }
            _ => None,
        }
    }

    /// A pair of endpoints of `a` and `b` that coincide through substitution constraints.
    fn shared_end(&mut self, a: EntityId, b: EntityId) -> Option<(bool, bool)> {
        for (pa, ea) in self.endpoints(a) {
            for (pb, eb) in self.endpoints(b) {
                let (xa, xb) = (self.point(pa), self.point(pb));
                if self.dsu.find(xa[0]) == self.dsu.find(xb[0])
                    && self.dsu.find(xa[1]) == self.dsu.find(xb[1])
                {
                    return Some((ea, eb));
                }
            }
        }
        None
    }

    fn dimension(&self, d: &Dimension) -> Result<f64, SkipReason> {
        let v = match d {
            Dimension::Value(v) => *v,
            Dimension::Expression(e) => self
                .request
                .parameters
                .resolve(e)
                .ok_or_else(|| SkipReason::UnresolvedParameter(e.clone()))?,
        };
        if v.is_finite() {
            Ok(v)
        } else {
            Err(SkipReason::InvalidValue)
        }
    }

    fn length(&self, d: &Dimension) -> Result<f64, SkipReason> {
        let v = self.dimension(d)?;
        if v < 0.0 {
            Err(SkipReason::InvalidValue)
        } else {
            Ok(v)
        }
    }

    /// Pass 2: emit the equations of a constraint that is not a pure substitution.
    fn equations(&mut self, cid: ConstraintId, c: &Constraint) -> Result<(), SkipReason> {
        use Constraint::*;
        let id = Some(cid);
        let bad = SkipReason::InvalidReference;
        let cat = |a: &[u32], b: &[u32]| [a, b].concat();
        match c {
            Coincident(a, b) => {
                let (p, curve) = match (self.is_point(*a), self.is_point(*b)) {
                    (true, false) => (*a, *b),
                    (false, true) => (*b, *a),
                    _ => return Err(bad),
                };
                let pr = self.point(p);
                if let Some(l) = self.line(curve) {
                    self.push(id, EqKind::PointLineDistance { target: 0.0 }, &cat(&pr, &l));
                } else if let Some((round, r)) = self.round(curve) {
                    self.push(id, EqKind::OnRound(round), &cat(&pr, &r));
                } else if let Some(e) = self.ellipse(curve) {
                    self.push(id, EqKind::OnEllipse, &cat(&pr, &e));
                } else {
                    return Err(bad);
                }
            }
            Collinear(a, b) => {
                let (la, lb) = (self.line(*a).ok_or(bad.clone())?, self.line(*b).ok_or(bad)?);
                for p in [&lb[0..2], &lb[2..4]] {
                    self.push(id, EqKind::PointLineDistance { target: 0.0 }, &cat(p, &la));
                }
            }
            Midpoint { point, curve } => {
                let p = self.point(*point);
                if let Some(l) = self.line(*curve) {
                    self.push(id, EqKind::Mid, &[p[0], l[0], l[2]]);
                    self.push(id, EqKind::Mid, &[p[1], l[1], l[3]]);
                } else if let Some(EntityKind::Arc { center, start, end }) = self.kind(*curve) {
                    let (c, s, e) = (self.point(*center), self.point(*start), self.point(*end));
                    // `p = c + r · n̂`, with n̂ the right normal of the chord start→end: the
                    // midpoint of a counter-clockwise arc for every sweep, so no branch to pick.
                    let raws = [p, c, s, e].concat();
                    self.push(id, EqKind::ArcMidpoint { axis: 0 }, &raws);
                    self.push(id, EqKind::ArcMidpoint { axis: 1 }, &raws);
                } else {
                    return Err(bad);
                }
            }
            Parallel(a, b) | Perpendicular(a, b) => {
                let (la, lb) = (self.line(*a).ok_or(bad.clone())?, self.line(*b).ok_or(bad)?);
                let kind = if matches!(c, Parallel(..)) {
                    EqKind::Parallel
                } else {
                    EqKind::Perpendicular
                };
                self.push(id, kind, &cat(&la, &lb));
            }
            Angle { a, b, value } => {
                let v = self.dimension(value)?;
                let (la, lb) = (self.line(*a).ok_or(bad.clone())?, self.line(*b).ok_or(bad)?);
                let raws = cat(&la, &lb);
                let current = self.eval(&EqKind::Angle { target: 0.0 }, &raws);
                let pi = std::f64::consts::PI;
                let target = [v, -v, pi - v, v - pi]
                    .into_iter()
                    .min_by(|x, y| {
                        wrap_angle(current - x)
                            .abs()
                            .total_cmp(&wrap_angle(current - y).abs())
                    })
                    .expect("non-empty");
                self.push(id, EqKind::Angle { target }, &raws);
            }
            Tangent(a, b) | Curvature(a, b) => {
                self.tangent(cid, *a, *b, matches!(c, Curvature(..)))?
            }
            Equal(a, b) => {
                if let (Some(la), Some(lb)) = (self.line(*a), self.line(*b)) {
                    self.push(id, EqKind::EqualLength, &cat(&la, &lb));
                } else if let (Some((ka, ra)), Some((kb, rb))) = (self.round(*a), self.round(*b)) {
                    self.push(id, EqKind::EqualRadius(ka, kb), &cat(&ra, &rb));
                } else {
                    return Err(bad);
                }
            }
            Symmetric { a, b, axis } => {
                let axis = self.line(*axis).ok_or(bad.clone())?;
                let pairs: Vec<([u32; 2], [u32; 2])> = if self.is_point(*a) && self.is_point(*b) {
                    vec![(self.point(*a), self.point(*b))]
                } else if let (Some(la), Some(lb)) = (self.line(*a), self.line(*b)) {
                    let (a0, a1) = ([la[0], la[1]], [la[2], la[3]]);
                    let (b0, b1) = ([lb[0], lb[1]], [lb[2], lb[3]]);
                    let miss = |s: &Self, p: [u32; 2], q: [u32; 2]| {
                        let r = [p.as_slice(), &q, &axis].concat();
                        s.eval(&EqKind::SymmetricMid, &r).powi(2)
                            + s.eval(&EqKind::SymmetricPerp, &r).powi(2)
                    };
                    if miss(self, a0, b0) + miss(self, a1, b1)
                        <= miss(self, a0, b1) + miss(self, a1, b0)
                    {
                        vec![(a0, b0), (a1, b1)]
                    } else {
                        vec![(a0, b1), (a1, b0)]
                    }
                } else if let (Some((ka, ra)), Some((kb, rb))) = (self.round(*a), self.round(*b)) {
                    self.push(id, EqKind::EqualRadius(ka, kb), &cat(&ra, &rb));
                    vec![([ra[0], ra[1]], [rb[0], rb[1]])]
                } else {
                    return Err(bad);
                };
                for (p, q) in pairs {
                    let r = [p.as_slice(), &q, &axis].concat();
                    self.push(id, EqKind::SymmetricMid, &r);
                    self.push(id, EqKind::SymmetricPerp, &r);
                }
            }
            Distance { a, b, value } => {
                let v = self.length(value)?;
                match (self.is_point(*a), self.is_point(*b)) {
                    (true, true) => self.point_distance(cid, self.point(*a), self.point(*b), v),
                    (true, false) | (false, true) => {
                        let (p, l) = if self.is_point(*a) {
                            (*a, *b)
                        } else {
                            (*b, *a)
                        };
                        let r = cat(&self.point(p), &self.line(l).ok_or(bad)?);
                        let side = self.eval(&EqKind::PointLineDistance { target: 0.0 }, &r);
                        self.push(
                            id,
                            EqKind::PointLineDistance {
                                target: v * sign(side),
                            },
                            &r,
                        );
                    }
                    (false, false) => {
                        let (la, lb) =
                            (self.line(*a).ok_or(bad.clone())?, self.line(*b).ok_or(bad)?);
                        let r = cat(&lb, &la);
                        let side = self.eval(&EqKind::MidLineDistance { target: 0.0 }, &r);
                        self.push(
                            id,
                            EqKind::MidLineDistance {
                                target: v * sign(side),
                            },
                            &r,
                        );
                    }
                }
            }
            Length { line, value } => {
                let v = self.length(value)?;
                let l = self.line(*line).ok_or(bad)?;
                self.point_distance(cid, [l[0], l[1]], [l[2], l[3]], v);
            }
            HorizontalDistance { a, b, value } | VerticalDistance { a, b, value } => {
                let v = self.length(value)?;
                let axis = usize::from(matches!(c, VerticalDistance { .. }));
                let (pa, pb) = (self.point(*a)[axis], self.point(*b)[axis]);
                // Keep the current side: target is `|pb - pa|` with the present sign.
                if self.value(pb) >= self.value(pa) {
                    self.push(id, EqKind::Diff { target: v }, &[pb, pa]);
                } else {
                    self.push(id, EqKind::Diff { target: v }, &[pa, pb]);
                }
            }
            Radius { curve, value } | Diameter { curve, value } => {
                let v = self.length(value)?;
                if v <= 0.0 {
                    return Err(SkipReason::InvalidValue);
                }
                let (round, r) = self.round(*curve).ok_or(bad)?;
                let scale = if matches!(c, Diameter { .. }) {
                    2.0
                } else {
                    1.0
                };
                self.push(
                    id,
                    EqKind::Radius {
                        round,
                        scale,
                        target: v,
                    },
                    &r,
                );
            }
            // Pure substitutions never get here.
            Concentric(..) | Horizontal(..) | Vertical(..) | HorizontalPoints(..)
            | VerticalPoints(..) => return Err(bad),
        }
        Ok(())
    }

    /// `|a - b| = v`. A zero distance is two coordinate equations: `|a - b|` has no useful
    /// gradient at zero and would count as one equation instead of two.
    fn point_distance(&mut self, id: ConstraintId, a: [u32; 2], b: [u32; 2], v: f64) {
        if v == 0.0 {
            self.push(Some(id), EqKind::Diff { target: 0.0 }, &[a[0], b[0]]);
            self.push(Some(id), EqKind::Diff { target: 0.0 }, &[a[1], b[1]]);
        } else {
            self.push(
                Some(id),
                EqKind::PointPointDistance { target: v },
                &[a, b].concat(),
            );
        }
    }

    fn tangent(
        &mut self,
        cid: ConstraintId,
        a: EntityId,
        b: EntityId,
        curvature: bool,
    ) -> Result<(), SkipReason> {
        let id = Some(cid);
        if !curvature {
            // Analytic tangency between a line or round curve and a round curve or ellipse.
            let (la, lb) = (self.line(a), self.line(b));
            let (ra, rb) = (self.round(a), self.round(b));
            let line_round = match (&la, &rb, &lb, &ra) {
                (Some(l), Some(r), _, _) | (_, _, Some(l), Some(r)) => Some((l.clone(), r.clone())),
                _ => None,
            };
            if let Some((l, (round, r))) = line_round {
                // An arc ending on the line's end (a fillet): the radius to that end is
                // perpendicular to the line. The distance form below has a vanishing
                // gradient there and would read as redundant with the shared point.
                let arc = if la.is_some() { b } else { a };
                if let Some(EntityKind::Arc { start, end, .. }) = self.kind(arc) {
                    let ends = [self.point(*start), self.point(*end)];
                    let line_ends = [[l[0], l[1]], [l[2], l[3]]];
                    if let Some(shared) = ends.into_iter().find(|p| line_ends.contains(p)) {
                        let raws = [&r[0..2], shared.as_slice(), l.as_slice()].concat();
                        self.push(id, EqKind::Perpendicular, &raws);
                        return Ok(());
                    }
                }
                let raws = [l.as_slice(), &r].concat();
                let side = self.eval(
                    &EqKind::PointLineDistance { target: 0.0 },
                    &[&r[0..2], l.as_slice()].concat(),
                );
                self.push(
                    id,
                    EqKind::TangentLineRound {
                        round,
                        sign: sign(side),
                    },
                    &raws,
                );
                return Ok(());
            }
            if let (Some((ka, va)), Some((kb, vb))) = (&ra, &rb) {
                let raws = [va.as_slice(), vb].concat();
                let vals = self.values(&raws);
                let ext = EqKind::TangentRoundRound {
                    a: *ka,
                    b: *kb,
                    mode: RoundTangency::External,
                };
                let r1 = EqKind::Radius {
                    round: *ka,
                    scale: 1.0,
                    target: 0.0,
                }
                .eval(&vals[..ka.len()]);
                let r2 = EqKind::Radius {
                    round: *kb,
                    scale: 1.0,
                    target: 0.0,
                }
                .eval(&vals[ka.len()..]);
                let int = EqKind::TangentRoundRound {
                    a: *ka,
                    b: *kb,
                    mode: RoundTangency::Internal {
                        sign: sign(r1 - r2),
                    },
                };
                let kind = if ext.eval(&vals).abs() <= int.eval(&vals).abs() {
                    ext
                } else {
                    int
                };
                self.push(id, kind, &raws);
                return Ok(());
            }
            let line_ellipse = match (&la, self.ellipse(b), &lb, self.ellipse(a)) {
                (Some(l), Some(e), _, _) | (_, _, Some(l), Some(e)) => Some((l.clone(), e)),
                _ => None,
            };
            if let Some((l, e)) = line_ellipse {
                let raws = [l.as_slice(), &e].concat();
                let side = self.eval(&EqKind::TangentLineEllipse { sign: 0.0 }, &raws);
                self.push(id, EqKind::TangentLineEllipse { sign: sign(side) }, &raws);
                return Ok(());
            }
        }
        // Otherwise: G1 (and G2) at a shared endpoint.
        let (ea, eb) = self
            .shared_end(a, b)
            .ok_or(SkipReason::NeedsSharedEndpoint)?;
        let (end_a, ra) = self.end(a, ea).ok_or(SkipReason::NeedsSharedEndpoint)?;
        let (end_b, rb) = self.end(b, eb).ok_or(SkipReason::NeedsSharedEndpoint)?;
        let raws = [ra, rb].concat();
        self.push(id, EqKind::EndTangent { a: end_a, b: end_b }, &raws);
        if curvature {
            self.push(id, EqKind::EndCurvature { a: end_a, b: end_b }, &raws);
        }
        Ok(())
    }
}

fn sign(v: f64) -> f64 {
    if v < 0.0 { -1.0 } else { 1.0 }
}
