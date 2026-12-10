# c360-sketch

2D sketches for Clone 360: entities on a plane, Fusion 360's constraint set, a numeric
constraint solver, and profile extraction for the modeling kernel.

## Document model

- A `Sketch` lives on a `SketchPlane` (model-space origin plus orthonormal x/y axes) and owns
  entities and constraints in id-indexed tables. Ids (`EntityId`, `ConstraintId`) are never
  reused, so a deleted entity's id cannot silently point at newer geometry.
- Entities: point, line, circle, arc (centre/start/end, counter-clockwise), ellipse (centre,
  semi-axes, rotation), control-point spline (clamped uniform B-spline). Curves reference
  their defining points by id; connected curves share a point entity, as in Fusion.
  `add_polyline` and `add_rectangle` build shared-corner geometry; `add_rectangle` also adds
  the horizontal/vertical constraints Fusion adds.
- Geometry: `Sketch::curve(id)` resolves a curve entity's point references into a
  `SketchCurve`, a closed enum over `c360_geometry`'s `Curve2` types (`Trimmed<Line2>`,
  `Circle2`, `Trimmed<Circle2>`, `Ellipse2`) plus `BSpline2` for the control-point spline.
  Profiles, the editing tools and export evaluate curves only through `Curve2`. Lines run
  over `[0, 1]`; circles and arcs use the polar angle from the sketch x axis; ellipses the
  eccentric angle from the longer semi-axis; splines `[0, 1]`. `BSpline2` moves to the
  geometry crate's NURBS type once that lands.
- Flags: `construction` (solved normally, never bounds a profile) and `fixed` (Fusion's
  Fix/Unfix; fixing a curve pins its defining points too).
- Constraints: coincident (point–point and point-on-curve), collinear, concentric, midpoint,
  parallel, perpendicular, horizontal, vertical (lines or point pairs), tangent, equal,
  symmetric, curvature (G2), and the dimensions distance, length, horizontal/vertical
  distance, radius, diameter and angle.
- Dimension values are a `Dimension`: a literal `f64` or an expression string. Expressions are
  resolved at solve time by a `ParameterResolver` (any `Fn(&str) -> Option<f64>`), which is
  how `c360-model` plugs in user parameters without this crate knowing about them.
  Lengths are in sketch units (mm), angles in radians.

## Solver

The design follows SolveSpace (substitution, minimum-norm Newton steps, rank tests) with
FreeCAD PlaneGCS's subsystem decomposition and Levenberg–Marquardt damping.

1. **Parameters.** Every point contributes `(x, y)`; circles their radius; ellipses their
   semi-axes and rotation. Arcs are three points plus an internal equation keeping the end on
   the circle through the start. Fixed entities make their parameters constants.
2. **Substitution.** Constraints that only equate two parameters (point–point coincident,
   horizontal, vertical, concentric, equal circles/ellipses) merge those parameters with a
   union–find instead of becoming equations. A typical rectangle goes from 8 unknowns and 4
   equations to 4 unknowns and 0 equations. Merging two parameters that are already merged
   is a redundant constraint; merging two fixed parameters with different values is a
   conflict. Each merged, non-fixed class becomes one solver variable.
3. **Equations.** Every other constraint becomes one or more scalar residuals
   (`solver/residual.rs`), each written once, generically over a `Real` trait. Evaluating with
   `f64` gives the residual; evaluating with a forward-mode dual number gives an exact
   Jacobian entry, so there are no finite-difference step sizes to tune and no hand-written
   derivatives to get wrong. Orientation choices (which side of a line, internal vs external
   tangency, which angle quadrant, which endpoints pair under symmetry) are taken from the
   current geometry when the system is built, so a solve never flips the sketch.
4. **Decomposition.** Variables connected through equations form independent components
   (PlaneGCS "subsystems"); each is solved on its own.
5. **Iteration.** Damped minimum-norm Gauss–Newton: `dx = W Jᵀ (J W Jᵀ + λI)⁻¹ (−f)`.
   Sketches are nearly always under-constrained, and the minimum-norm step moves geometry as
   little as possible, so unconstrained entities stay where the user drew them. `λ` follows
   Levenberg–Marquardt (shrink on success, grow on failure); it also keeps the step defined
   when equations are redundant. Convergence is `|f| ≤ 1e-10` per equation, or a few ulps of
   the equation's largest input when that is larger (sketches far from the origin). If the iteration stalls because a
   violated row's gradient vanishes on degenerate geometry (a distance between coincident
   points, the length of a zero-length line), its variables are nudged by a tiny
   deterministic offset once and the iteration continues.
6. **Dragging.** A drag frame (`SolveRequest::drag`) moves the dragged points to the cursor
   and gives their variables a tiny step weight `W`, so the minimum-norm step satisfies the
   constraints by moving everything else first. The solve is warm-started from the previous
   frame's geometry and skips analysis, so it typically converges in 1–3 iterations.
7. **Analysis.** After every full solve, failed or not, the sketch is rebuilt *without*
   substitution at the solved values, so substitution constraints become rows too, and the
   augmented Jacobian `[J | f]` is reduced to sparse row echelon form with rows taken in
   creation order (internal equations first). A row that reduces to zero depends on earlier
   rows, so the *newest* constraint of a dependent set is reported. A constraint is
   `redundant` when all its rows hold and are dependent or fixed-only (one trivially
   satisfied row, like a collinear line's shared endpoint, does not make it redundant). After
   a failed solve it is `conflicting` when a fixed-only row is violated, or when a dependent
   row's residual does not reduce to zero with it: the linearised equations it depends on
   have no common solution, which is what a least-squares minimum with nonzero residual
   looks like. Because a stall at a degenerate minimum (two distance circles that cannot
   meet) stops just short of exact dependence, a failed solve also treats a row as dependent
   when satisfying it would take a step over 1000 times the size of its component. A row
   whose gradient vanishes outright (a distance between points other constraints force
   together) is reported itself, even if those constraints are newer. Components that ran out of iterations prove nothing and blame nobody; the
   report says `Failed`. `dof = variables − rank`. A variable is determined when its unit
   vector lies in the row space (its pivot row has no free-column entries); entities with an
   undetermined parameter are listed in `under_constrained` (Fusion's blue vs black geometry).
   Degenerate geometry (a zero-length line) has no direction; its residuals use a floored
   length, so constraints on that direction hold vacuously rather than producing NaN.
8. **Failure handling.** If the solve does not converge the sketch is left unchanged and the
   report says why (`OverConstrained` with the conflicting constraints, or `Failed`).
   Constraints that cannot be applied (unresolved expression, tangency between curves that
   need a shared endpoint but have none, references broken through `entity_mut`) are listed
   in `skipped` and do not block the rest. A fixed arc whose end is off its circle is listed
   in `inconsistent`.
9. **Linear algebra.** `J W Jᵀ` couples two equations only when they share a variable, so the
   step is solved with a sparse `L D Lᵀ` factorisation (greedy minimum-degree ordering on the
   elimination graph). Ordering and symbolic analysis run once per component per solve;
   each iteration only refactors numerically.

### Residuals

| Constraint | Residual(s) |
|---|---|
| coincident point–line | signed distance from the line |
| coincident point–circle/arc | `|p − c| − r` |
| coincident point–ellipse | distance-scaled implicit form, exact on circles |
| collinear | both endpoints of line 2 on line 1 |
| midpoint (line) | `p − (a + b)/2` per axis |
| midpoint (arc) | `m − (c + r·n̂)` per axis, `n̂` the right normal of the chord start→end (unique for any sweep) |
| parallel / perpendicular | sine / cosine of the angle between the lines |
| tangent line–circle/arc | signed centre distance `∓ r` |
| tangent circle–circle | centre distance `− (r₁ + r₂)` or `− |r₁ − r₂|` |
| tangent line–ellipse | signed centre distance `−` ellipse support function |
| tangent at shared endpoint | angle between one end tangent and the reverse of the other (G1; a cusp is not a root) |
| curvature | G1 plus `κ₁ + κ₂ = 0` with curvatures signed along the direction away from the joint; a spline end reads only its three nearest control points |
| equal | length difference / radius difference (substituted for circles, ellipses) |
| symmetric | midpoint on the axis, connecting segment perpendicular to the axis |
| distance / length | `|a − b| − d` (two coordinate equations when `d = 0`); point–line and line–line use the signed distance with the current side |
| horizontal/vertical distance | coordinate difference with the current sign |
| radius / diameter | `r − d`, `2r − d` |
| angle | `atan2(cross, dot) − θ`, wrapped, nearest quadrant kept |

## Profiles

`Sketch::profiles()` returns the closed regions bounded by the non-construction curves, the
way Fusion highlights them for Extrude: each `Profile` is an outer loop (counter-clockwise)
plus holes (clockwise), and each loop lists the curve pieces it runs along
(`ProfileCurve { entity, start, end }` in the curve's own parameterisation, evaluated with
`Sketch::curve_point`) and a polyline for display, picking and containment.

1. **Splitting.** Every pair of curves whose bounding boxes overlap is intersected:
   analytically for line–line, line–circle/arc and circle–circle (tangency within
   tolerance counts as one touching point); for ellipses and splines, crossings of their
   polylines are refined with Newton's method on the exact curves, and places where the
   polylines only come close are searched for a touching point (golden-section search on
   the distance, which stays well conditioned at a tangency). Curve ends lying on
   another curve (T junctions, tangent ends) cut it too.
2. **Graph.** Cut points closer than `1e-8 ×` the sketch size become one vertex, and the
   pieces between them become edges (a closed curve with no cuts is a single edge from a
   seam vertex to itself). Pieces that run between the same vertices along the same path
   (a side shared by two rectangles, a line drawn over another) are kept once. Dangling
   chains and bridges cannot bound a region and are pruned.
3. **Faces.** Arriving at a vertex, the walk continues along the edge just clockwise of the
   way back, which traces every face with the face on its left. Departure directions are
   measured a short arc length along each curve, so curves leaving a vertex tangent to
   each other (a line tangent to an arc, internally tangent circles) are ordered by
   curvature. Counter-clockwise walks are bounded faces; the clockwise walk of each
   connected piece of geometry is its outer boundary.
4. **Nesting.** Each outer boundary becomes a hole of the smallest face of another piece
   that contains it, so a rectangle with a circle inside gives two profiles: the plate with
   a hole, and the disk.

Limits: a spline crossing itself is not split at the crossing.

## Editing tools

`src/edit/` holds Fusion's sketch Modify and Create tools as `Sketch` methods. Each edits
the sketch without solving it and returns an `EditResult` (created, modified and removed
entity ids); on failure the sketch is unchanged.

| Tool | Method | Notes |
|---|---|---|
| Trim | `trim(curve, pick)` | Removes the piece between the crossings around `pick`; a curve nothing crosses is deleted. Middle pieces split into a collinear (line) or equal concentric (arc) pair; a circle becomes an arc. New ends get coincident constraints with the cutting curve. |
| Extend | `extend(curve, pick)` | Lines and arcs, nearest end to the next crossing. |
| Break | `break_curve(curve, pick)` | Splits at the crossings around `pick`, keeping all pieces (sharing end points). |
| Offset | `offset(curves, d)` | A connected chain of lines/arcs (outwards for closed chains, left for open ones) or circles. Joints meet where the offset carriers cross; lines get parallel + distance constraints, arcs share the original centre. |
| Mirror | `mirror(entities, axis)` | Symmetric constraints per copied point, equal for circles/ellipses; points on the axis are shared. |
| Rectangular / circular pattern | `rectangular_pattern`, `circular_pattern` | Copies constraints internal to the pattern set (horizontal/vertical only where the copy keeps them). |
| Fillet | `fillet(a, b, r)` | Lines and arcs sharing an end, or two lines whose extensions cross; tangent + radius constraints. |
| Chamfer | `chamfer(a, b, d1, d2)` | Lines; distance–distance. |
| Project / Include | `project(&Projectable)` | Points, segments, circles, ellipses and any `Curve3` onto the plane, as fixed geometry: exact lines, circles, arcs and ellipses where the sketch can hold them, otherwise a spline fitted by `fit_spline`. |

Crossings come from the profile code's intersector, so tools and profiles agree on where
curves meet. Limits: ellipses and splines can be deleted by Trim but not cut (the sketch
has no elliptical arcs or knot insertion yet), and Extend/Break/Offset/Fillet do not take
them. `tests/editing.rs` runs every tool on the bracket reference sketch.

## Performance

`cargo bench -p c360-sketch` runs criterion benchmarks on two 500-constraint sketches
(`benches/scenarios/mod.rs`), solving from a perturbed drawing. Target: under 16 ms (one frame at
60 Hz). On a cloud VM core:

| Sketch | Solve | Solve + analysis | Drag frame |
|---|---|---|---|
| mixed chain (rectangles, circles, tangent lines; 504 constraints) | 0.7 ms | 1.1 ms | 0.6 ms |
| coupled chain (no substitutions, one 504-equation component) | 1.9 ms | 2.5 ms | 1.9 ms |

`Sketch::profiles()` on the solved mixed chain (252 curves) takes 1.6 ms.

## Testing

`cargo test -p c360-sketch` runs unit tests (dual numbers vs finite differences for every
residual, spline evaluation, sparse factorisation vs dense Cholesky, model editing),
per-constraint geometric tests in `tests/constraints.rs`, profile extraction (holes,
overlaps, tangencies, T junctions, splines and ellipses) in `tests/profiles.rs`, solver behaviour (drag,
redundancy, conflicts, failures) in `tests/solver.rs`, and checks that the benchmark sketches
solve fully constrained.
