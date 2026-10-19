# ADR 0001: Geometry kernel

- Status: Proposed
- Date: 2026-10-19
- Deciders: Mariyan (owner), Claude (drafting)
- Related: [ADR 0002: Math library](0002-math-library.md)

## Summary

Write our own B-rep kernel in Rust as the product (option 5). Do not fork
truck, but port selected truck algorithms into our own types with
Apache-2.0 attribution. Run OpenCASCADE only in a separate test crate behind
a feature flag, as an oracle for parity tests and STEP round-trips. It is
never linked into a release build. Every layer above `c360-kernel` talks to
the kernel through an object-safe `ModelingKernel` trait. Each operation on
that trait returns shape history, which the persistent naming in `c360-model`
is built on.

## Context

The goal is a Fusion-360-class mechanical CAD application in Rust that runs
on Linux first, and also on Windows and macOS. The geometry kernel is the
component every feature depends on: sketches become profiles, profiles
become solids, and the solids are combined, filleted, shelled, drafted,
tessellated for the viewport and written to STEP. Its quality caps the
quality of the whole product. It is also the largest and riskiest single
piece of work.

Requirements, from the Fusion feature set (see the roadmap,
`docs/roadmap/`, in PR #2):

- Solids and surfaces with exact geometry: lines, conics, planes, quadrics,
  tori, NURBS curves and surfaces, offset surfaces.
- Construction: extrude (distance, symmetric, to face), revolve, sweep
  along a path, loft with rails, plus patterns and mirror through
  transforms.
- Booleans (join, cut, intersect) that handle the degenerate cases
  parametric modeling produces all the time. Typical cases: coplanar faces
  from a sketch on a face, coincident edges, tangent cylinders.
- Fillets (constant, variable, chord, setback corners), chamfers, shell,
  draft, press-pull and offset faces, split body, thicken.
- Persistent naming: a feature that references "this edge" must still find
  it after an upstream edit. The kernel cannot do this alone, but must
  report history (which output entity came from which input) for
  `c360-model` to build on.
- Tessellation for the viewport and for STL/3MF export. Import and export
  of STEP AP203/AP214/AP242.
- Deterministic results and no panics: an operation either succeeds or
  returns an actionable error.
- Pure Rust where it matters. The user asked for a Rust port, and a C++
  kernel would make the core of the product C++.

Candidates were inspected from their source at the following revisions,
with builds and probes run in a Linux container (4 cores, 15 GB RAM):

| Candidate | Revision | Licence |
|---|---|---|
| truck (ricosjp/truck) | `78d699b`, committed 2026-10-19 | Apache-2.0 |
| Fornjot (hannobraun/fornjot) | `7e85668`, committed 2026-06-19 | 0BSD |
| monstertruck (virtualritz/monstertruck) | `d2ad1ed`, committed 2026-10-07 | Apache-2.0 |
| opencascade-rs (bschwind/opencascade-rs), vendoring OCCT 7.8.1 through `occt-sys` | `32758df`, committed 2026-08-24 | LGPL-2.1 (the bindings) and LGPL-2.1 with the Open CASCADE Exception (OCCT) |

## Options

### Option 1: Pure-Rust B-rep kernel built in-house

Everything is written by us: NURBS and analytic geometry, B-rep topology,
surface-surface intersection, booleans, fillets, healing and tessellation.

What this takes, as honestly as it can be estimated:

| Subsystem | Content | Difficulty |
|---|---|---|
| Geometry core | NURBS evaluation and derivatives, knot insertion and removal, degree elevation, splitting, fitting. Analytic curves and surfaces. Point projection and inversion. Bounding volumes. | Moderate. Well documented (Piegl and Tiller, *The NURBS Book*). |
| Topology | Arena B-rep with typed ids, Euler operators, orientation, validity checks, serialization. | Moderate. |
| Primitive operations | Extrude and revolve of planar profiles, transforms, patterns. | Moderate. |
| Intersections | Curve-curve, curve-surface and surface-surface (SSI): analytic special cases, then subdivision plus marching for NURBS. Tangential and singular cases. | Hard. This is the core of booleans and fillets. |
| Booleans | Face splitting, classification, coincident and tangent geometry, rebuilding topology. | Hard. The robustness tail is long. |
| Sweep and loft | Sweep along a path with frame control, loft through sections with rails. | Moderate to hard. |
| Fillets and chamfers | Rolling-ball blend surfaces, chains of edges, vertex blends where 3+ fillets meet, setbacks, variable radius. | Very hard. Fillets fail in every commercial kernel, at the margins. |
| Shell, offset, draft | Offset surfaces, offset self-intersection, face extension. | Hard. |
| Healing | Gap closing, tolerance growth, orientation repair, sliver removal for imported STEP. | Hard, and only data-driven. |
| Tessellation | Watertight, tolerance-driven, incremental. | Moderate. |

Parasolid and ACIS are products of decades of work by large teams. OCCT has
been developed since the 1990s. Booleans and fillets are where that time
went, mostly in degenerate cases. A new kernel reaches the point "handles
the typical prismatic and turned mechanical part" fairly quickly. It reaches
"handles whatever users throw at it" only by accumulating thousands of
failing cases and fixing them. That cannot be planned, only measured, which
is why the decision below puts a reference oracle and a test corpus next to
the kernel from day one.

- Pros: one language, full control of the tolerance model, the data
  structures and the history needed for persistent naming. No licensing
  constraints. Builds anywhere `cargo` does, including WebAssembly.
- Cons: the longest path to a usable product. Robustness is earned per case.

### Option 2: Build on truck

truck is a modular, actively developed Rust kernel (15 crates, about 72k
lines; the last commit is the day of this ADR). It was evaluated by reading
the code, running its test suites (all passing) and running a probe of
booleans and modeling operations, which is saved in
[`evidence/truck-boolprobe`](evidence/truck-boolprobe/src/main.rs).

What it provides:

- Solid NURBS: `KnotVec`, B-spline and NURBS curves and surfaces, knot
  insertion and removal, degree elevation, Bézier decomposition, cut,
  concat, interpolation, least squares (`truck-geometry/src/nurbs/`).
  Analytic: Line, Plane, Sphere, Torus, conics. Cylinders and cones are
  `RevolutedCurve<Line>`. Decorators for revolved, extruded, offset and
  intersection curves and surfaces.
- Point inversion: a grid presearch followed by Newton
  (`truck-geotrait/src/algo/`).
- Topology generic over point, curve and surface types:
  `Vertex`/`Edge`/`Face` hold `Arc<Mutex<_>>` geometry
  (`truck-topology/src/lib.rs`).
- Modeling: `tsweep` (extrude), `rsweep` (revolve), homotopy (ruled)
  surfaces, primitives (`truck-modeling/src/builder.rs`).
- Booleans: `and`/`or` (`truck-shapeops`).
- Fillets: single-edge fillets only, unreleased. The crate docs state
  "Fillets can be applied to a single edge whose end vertices are each
  adjacent to exactly three faces" (`truck-shapeops/src/lib.rs:13`).
- Tessellation: shared edge polylines plus constrained Delaunay in UV with
  `spade`, parallel over faces (`truck-meshalgo`).
- STEP: about 60 entities imported through `ruststep`, export as AP203,
  assemblies (`truck-stepio`).

What the probe found (tolerance 0.05, unit cube and cylinders):

| Case | Result |
|---|---|
| cube − cylinder, through and blind holes | OK, closed solid, about 0.05–0.13 s |
| cube ∩ cube and cube ∪ cube, general position | OK, exact volume |
| perpendicular cylinders, radii 0.3 and 0.2 | OK, volume 0.738 against an analytic 0.746 |
| perpendicular cylinders, equal radius | **fails** (`None`) |
| cube ∪ cube sharing coplanar faces | **fails** |
| cube − cube with a coplanar top face | **fails** |
| cubes touching on a face | **fails** |
| cylinder tangent to a cube face | **fails** |
| extrude a face of a boolean result | **panics**: `unimplemented!()` at `truck-modeling/src/geometry.rs:318` |

The crate docs say so themselves: "Boolean operations are currently
supported only for shapes where faces intersect transversally"
(`truck-shapeops/src/lib.rs:7`). The causes are structural:

- **SSI is mesh-based.** Both shells are tessellated, the triangle meshes
  are intersected, the segments are chained into polylines, and each point
  is then refined by Newton. Coincident and tangent geometry has no
  transversal mesh crossing to find, and intersection loops smaller than
  the mesh tolerance can be missed.
- **Boolean results carry `IntersectionCurve` edges even where the true
  curve is a line**, and `truck-modeling`'s operations don't handle them.
  So a feature tree can't extrude, revolve or loft from a cut.
- **Entity ids are pointer addresses** (`ID(ptr as usize)` in
  `truck-base/src/id.rs`). They change on clone and deserialize. There is
  no attribute or naming layer, so persistent naming must be built from
  scratch anyway.
- **cgmath is in the public API** (`truck_base::cgmath64`). cgmath is
  largely unmaintained and conflicts with ADR 0002.
- **Errors are coarse.** Booleans return `Option<Solid>`. There are about
  1.9 `unwrap`/`expect`/`panic!`/`unimplemented!` per 100 lines in
  `truck-shapeops`. STEP import drops edges it can't resolve with only an
  `eprintln!` (`truck-stepio/src/in/convert.rs:85`).
- **The API changes freely.** There are no release dates or MSRV, the
  Unreleased section has about 90 items, and past releases made breaking
  renames.

**monstertruck** (virtualritz/monstertruck, Apache-2.0, `d2ad1ed`,
2026-10-07) is an active fork of truck. It changes four things that matter
here:

- Booleans return `Result<Solid, ShapeOpsError>`.
- The fillet engine is rewritten, with per-edge radii, chains and chamfers.
- A seam-edge healing pass was added.
- There is an opt-in `StableId`.

The same probe ported to it
([`evidence/monstertruck-boolprobe`](evidence/monstertruck-boolprobe/src/main.rs))
gives these results:

| Case | Result |
|---|---|
| The cases truck passed | Pass, 2–6x faster, and STEP round-trips cleanly |
| The five degenerate cases truck failed | Still fail, now as `Err(InvalidOutputShell { .., NotClosedShell })` |
| Extrude a face of a boolean result | Still panics (`monstertruck-modeling/src/geometry/surface.rs:676`) |
| Fillet, r 0.1, on one cube edge | Works |
| Fillet on the hole rim of cube − cylinder | Returns `Ok` with an open shell. It is rolled back only if the env var `MT_FILLET_STRICT_CLOSED` is set (`monstertruck-fillet/src/edge_select.rs:714`) |

Its booleans still intersect tessellations
(`monstertruck-solid/src/transversal/classic/mod.rs:90`). Its README says it
reverted upstream truck's boolean rewrite after that rewrite regressed
tests. `StableId` is unique only within one solid, and booleans and fillets
don't propagate it, so there is still no history. monstertruck is the better
of the two to port from, especially its fillet and healing code, and it
does not change the fork-or-fresh answer below.

**Fork truck or write fresh?** A fork would keep truck's geometry and replace
its topology (for typed ids and history), its math types (for nalgebra), its
booleans (for robust SSI), its error handling and its operation set. That is
everything except `truck-geometry`, `truck-meshalgo`'s approach and
`truck-stepio`'s mapping tables. A fork that rewrites most of what it forks
inherits the coupling (generic `Arc<Mutex>` topology, cgmath, the narrow
`Curve`/`Surface` enums) without the benefit. So we **write fresh and port
selectively**. The algorithms in `truck-geometry` (knot operations, degree
elevation, fitting, inversion), truck's shared-edge tessellation scheme and
`truck-stepio`'s entity mapping are ported into our crates (taken from
monstertruck where its version is the fixed one, and later its fillet
code as a reference), adapted to
nalgebra and our error model. Each ported file keeps a header naming its
truck source file and revision, and the repository gets a `NOTICE` entry, as
Apache-2.0 §4 requires. `ruststep` (the STEP parser truck uses, also by
RICOS) is evaluated as a direct dependency of `c360-io`.

Note: SolidCraft is a working CAD application built on truck (see
`docs/roadmap/LANDSCAPE.md` in PR #2). That shows truck is usable for a constrained
product. It doesn't change the analysis for a Fusion-class one, which needs
the degenerate boolean cases and persistent naming.

### Option 3: Fornjot

Fornjot is **shut down**. Its README opens with "This project has been shut
down. Its goals were never reached." (commit `2b58da6`, 2026-06-19). The
last crates.io release is 0.49.0 (2024-03-21). The 2026 mainline was being
merged into one unpublished `fj` crate when work stopped.

Its B-rep model is careful about validity: `Store<T>`/`Handle<T>` arenas
with identity-based handles, and a validation layer with configurable
`identical_max_distance` and `distinct_min_distance`
(`crates/fj/src/core/validation/`). But its geometry stops at lines and
circles (`core/geometry/path.rs`), and its surfaces are swept lines and
circles. There are no booleans: `Merge for Solid` only appends shells
(`core/operations/merge.rs`). There is no NURBS and no STEP. Its final
experiment turned toward a mesh-first hybrid that approximates all geometry
to polylines and triangles up front (`core/new/approx/mod.rs`), which
abandons exact geometry altogether.

It is not reusable as a kernel. Under 0BSD we may freely copy ideas or code:
the validation-check framework and its explicit tolerance concepts are worth
studying for `c360-topology`.

### Option 4: OpenCASCADE via opencascade-rs

OCCT is the only open-source kernel with production-grade booleans,
fillets, offsets, healing and STEP. FreeCAD, KiCad's 3D export, CadQuery
and build123d all use it. opencascade-rs is the most complete Rust binding
for it.

**Bindings.** There are 41 hand-written `cxx::bridge` modules
(`crates/opencascade-sys/src/*.rs`), covering about 127 OCCT types and 415
functions, with an ergonomic layer of about 3.7k lines in
`crates/opencascade`.

- **Bound:** Fuse, Cut and Common; constant and variable fillets; chamfer;
  offset and thick solid; loft (`ThruSections`); pipe sweeps; prism and
  revolve; `UnifySameDomain`; STEP and IGES read and write; STL write;
  `BRepMesh`; mass properties.
- **Not bound:**
  - XDE/XCAF (assemblies, colours, names; no `STEPCAFControl`) and
    OCAF/`TNaming`.
  - `ShapeFix`, sewing and `BRepCheck`.
  - The boolean fuzzy value and parallel mode, `BOPAlgo_Splitter`, draft
    and most of `BRepFeat`.
  - STL import and progress/cancel callbacks.
- **Shape history is effectively absent.** The only binding is
  `BRepAlgoAPI_Cut::Generated` (`src/b_rep_algo_api.rs:37`). There is no
  `Modified`/`IsDeleted` for fillet, chamfer, prism, revolve, pipe or loft,
  so persistent naming would need new bindings.
- **C++ exceptions abort the process.** Only 2 of the 415 functions return
  `Result`. A 20 mm fillet on a 10 mm box printed `terminate called after
  throwing an instance of 'StdFail_NotDone'` and exited with code 134, and
  `catch_unwind` cannot intercept it. For an interactive CAD app, where users
  type impossible radii all the time, that alone rules out using these
  bindings as they are.

**Build, measured on this container** (4 cores, rustc 1.97, g++ 13.3,
cmake 3.28):

- `occt-sys` 7.8.1 vendors the OCCT 7.8.1 source (121 MB, 5,709 `.cxx`
  files) and builds it with cmake as static libraries. Visualization and
  Draw are stripped out, but DataExchange still pulls in 47 toolkits.
- **A cold `cargo build --release` took 2,739 s (about 46 minutes)**,
  almost all of it compiling OCCT. Later crates reuse the built OCCT, and
  rebuilding one dependent crate took 70 s.
- The first build failed at the very end. `opencascade-sys` reported 143
  errors, with its `cxx::bridge` macros unexpanded. An identical re-run
  passed, and the cause was not found.
- The target directory peaked at 2.0 GB (the OCCT build tree alone is
  1.2 GB).
- The `write_model` example binary is **40.6 MB, or 33.1 MB stripped**, and
  depends only on libstdc++ and libc.
- The examples ran correctly and wrote valid AP214 STEP files. The bottle
  example took 2.5 s.
- Upstream CI runs only on `ubuntu-latest`; Windows and macOS are never
  built there. Using it on Windows and macOS means owning that
  cross-platform C++ build ourselves.

**Licence.**

- OCCT is LGPL-2.1 with the Open CASCADE Exception 1.0 (checked against
  `LICENSE_LGPL_21.txt` and `OCCT_LGPL_EXCEPTION.txt` in the vendored
  source). The exception covers only code instantiated from OCCT headers
  (templates and inlines). It does not lift LGPL §6 for the library
  itself.
- `occt-sys` hard-codes static linking. Shipping a statically linked binary
  under any licence means also providing object files or source so users
  can relink against a modified OCCT, plus the notices.
- The `--no-default-features` path links a system OCCT dynamically, which
  is the usual compliant route. But that means shipping our own shared
  OCCT builds on Windows and macOS.
- The binding crates themselves are also LGPL-2.1.

**Maintenance.** opencascade-rs is a spare-time project ("API is still in
flux"), last committed 2026-08-24, still on OCCT 7.8. Its README is partly
stale.

**Fit with the goal.** With OCCT, the kernel (the part of a CAD application
that determines what it can do) is C++, and the Rust code is a front end.
That contradicts the user's request for a Rust port. It is the fastest route
to features, but it pays for that with a C++ build on every developer
machine and CI runner, a much larger binary, LGPL compliance work, abort on
error unless we write our own exception-safe bindings, and no history API
for persistent naming unless we bind it ourselves.

**For the oracle we bind OCCT ourselves.** `c360-kernel-occt` uses `occt-sys`
for the C++ build, but has its own small `cxx` bridge with these
properties:
- Every call is wrapped in `try`/`catch` and returns a `Result`.
- It exposes exactly what parity testing needs: booleans with fuzzy value,
  fillet, chamfer, shell, draft, `BRepCheck_Analyzer`, `GProp`, `BRepMesh`,
  `STEPCAFControl_Reader`, and the history maps of each operation.
- B-rep conversion goes to and from `c360_topology::Solid`.

That is a few thousand lines of our code, built only under `occt-oracle`.

### Option 5: Hybrid, an in-house kernel behind a trait with OCCT as an oracle

Option 1, plus a `ModelingKernel` trait in `c360-kernel` that both our
kernel and an OCCT adapter implement. The OCCT adapter lives in its own
crate, `c360-kernel-occt`. It is built only by a parity-test crate behind
the cargo feature `occt-oracle`, and it is not a dependency of `c360-app`.

What the oracle buys:

1. **Correctness signal from day one.** Every kernel test scenario runs on
   both backends. The comparisons are validity (`BRepCheck_Analyzer` on our
   result converted to OCCT), volume, area and centroid within tolerance,
   face, edge and vertex counts by surface type, and the Hausdorff distance
   between tessellations. A disagreement is a bug in one of them, and
   usually in ours.
2. **Fuzzing with a judge.** Property tests generate random sequences of
   primitives, transforms and booleans, and differential-test them against
   OCCT. This is how the robustness tail in option 1 becomes measurable.
3. **STEP ground truth.** OCCT's `STEPCAFControl` reader is the reference for
   our importer on a corpus of real files (the NIST CAD test models and
   samples from the ABC dataset).
4. **Fallback leverage, if it is ever needed.** Because the trait takes and
   returns our own `Solid`, a single operation could be delegated to OCCT
   without the rest of the app noticing. That is a deliberate escape hatch,
   not the plan. Shipping it would bring back the licensing and build costs
   of option 4.

Costs: the adapter needs a converter between our B-rep and `TopoDS_Shape` in
both directions. It is a few thousand lines and doubles as a test of our
geometry coverage. It also needs our own exception-safe bindings, because
opencascade-rs aborts on OCCT errors and has no history API (see option 4).
And it needs a CI job that builds OCCT, which took 46 minutes cold here.
That job is cached and runs on Linux only.

## Cross-cutting design

These apply to whichever option is chosen; for the recommended option they
are requirements on the in-house kernel.

### Tolerance model

A B-rep kernel is only as robust as its tolerance model. Both OCCT
(`Precision::Confusion() = 1e-7`, per-vertex/edge/face tolerances) and
Parasolid (fixed size box and linear resolution) use the same idea: one
global resolution below which two points are the same point, plus per-entity
tolerances that can only grow, for geometry that came from somewhere sloppier.

We adopt:

| Constant | Value | Meaning |
|---|---|---|
| Internal length unit | millimetre | UI and files convert at the boundary |
| `SIZE_BOX` | 1e6 mm (±500 m) | Largest coordinate a model may use |
| `LINEAR_RESOLUTION` | 1e-6 mm | Two points closer than this are coincident |
| `ANGULAR_RESOLUTION` | 1e-12 rad | Two directions closer than this are parallel |

Checks:

- At 1e6 mm, f64 spacing is about 1.2e-10 mm, four orders of magnitude
  below `LINEAR_RESOLUTION`. Arithmetic noise inside the size box never
  reaches the resolution.
- `ANGULAR_RESOLUTION × SIZE_BOX = LINEAR_RESOLUTION`. Two directions
  judged parallel never drift apart by more than the linear resolution
  anywhere in the box. OCCT's `Precision::Angular()` is also 1e-12.
- `c360_core_math::Tolerance::DEFAULT` currently uses 1e-6 linear and 1e-9
  rad angular. Its angular value should move to 1e-12 when the geometry
  work lands.

Rules:

1. Every `Vertex`, `Edge` and `Face` carries a tolerance, defaulting to
   `LINEAR_RESOLUTION`. Imported geometry (STEP files are routinely
   accurate only to 1e-3 to 1e-5 mm) keeps its looser tolerance instead of
   being forced to ours; operations honour the larger of the two tolerances
   involved. Healing may increase a tolerance; nothing silently decreases it.
2. Parametric tolerances are derived, never global: a UV tolerance on a face
   is `LINEAR_RESOLUTION / |dS/du|` evaluated locally, so degenerate regions
   (sphere poles, cone apex) are handled explicitly rather than by luck.
3. Every topological decision (is this vertex on that edge, does this curve
   lie in that face) is made once, recorded in the topology, and reused.
   Re-deriving the same fact twice from floating geometry and getting two
   answers is the root cause of most boolean failures.
4. A validity checker (`Body::validate`) asserts these invariants after
   every operation in debug builds and in the test suite: closed shells,
   consistent orientation, vertices within tolerance of their edges' curves,
   edges within tolerance of both faces' surfaces, no self-intersections.

### Exact vs floating arithmetic for booleans

Exact arithmetic is not viable for a NURBS kernel. The intersection curve of
two bicubic patches is an algebraic curve of very high degree (up to degree
324 for two bicubic Bézier patches in implicit form) that cannot be
represented as a NURBS curve at all; every production kernel approximates it
to tolerance. Exact rational or algebraic number arithmetic works for
polyhedra (CGAL's Nef polyhedra, mesh booleans) and nowhere else.

So we use **f64 plus exact predicates where the decision is combinatorial**:

- **Robust predicates.** Orientation (`orient2d`, `orient3d`) and
  `incircle`/`insphere` use Shewchuk's adaptive-precision predicates (the
  `robust` crate), which are exact for f64 inputs and cost little more than
  the naive formula in the common case. They drive point-in-loop
  classification in UV space, polygon/loop orientation, constrained
  Delaunay triangulation, and the polyhedral (mesh workspace) booleans.
- **Analytic special cases first.** Plane/plane, plane/quadric and the
  common quadric/quadric pairs (coaxial cylinders, cylinder/sphere, etc.)
  have closed-form intersections: lines, circles, ellipses. These cover the
  majority of mechanical parts and are both exact up to f64 and fast.
- **General SSI by subdivision plus marching.** For NURBS/NURBS: recursive
  subdivision with bounding boxes (or interval arithmetic) to find every
  branch and seed points, including tangential and closed loops; Newton
  refinement; marching with step control bounded by curvature and the
  linear tolerance; the result fitted to a B-spline with the two UV
  pcurves kept alongside. Missing a small loop is the classic failure mode,
  so seeding is exhaustive, not heuristic.
- **Tolerance-aware coincidence.** Coplanar and co-cylindrical faces, edges
  lying in faces and touching vertices are detected explicitly (using rule
  3 above) before general intersection runs. These are exactly the cases
  that appear constantly in parametric modeling (a sketch on a face,
  extruded back into the same body).
- **Interval arithmetic** (an `Interval` type in `core-math`) for certified
  bounding of NURBS patches during subdivision, where a missed overlap would
  drop an intersection branch.

### Tessellation for the viewport

The renderer never sees B-rep geometry, only meshes the kernel produces:

1. **Edges first.** Each edge is discretised once to a polyline that meets
   a chordal deviation (default 0.01 mm or 0.1% of model size, whichever is
   larger) and an angular deviation (default 15°). Both faces sharing that
   edge reuse the same points, so the mesh is watertight by construction
   (needed for STL/3MF export and the CAM thread, not only for looks).
2. **Faces in parameter space.** Each face's trimmed UV domain is meshed by
   constrained Delaunay triangulation (the `spade` crate, built on robust
   predicates) with the boundary polylines as constraints, then refined by
   inserting points where the 3D chordal or normal deviation exceeds the
   target. Planar faces skip refinement. Normals come from the exact
   surface, not from triangle averaging, so shading is smooth at any
   density.
3. **Per-triangle face IDs and per-segment edge IDs** go to the GPU so
   picking returns topology entities directly.
4. **Incremental and parallel.** Faces are tessellated in parallel
   (`rayon`), cached by `(FaceId, geometry version)`, and only modified
   faces are re-meshed after an edit. During a drag a coarse level is used;
   the fine level follows asynchronously.
5. The same tessellator serves export (STL, 3MF, OBJ) with user-chosen
   tolerances.

### STEP import and export

STEP (ISO 10303 AP203/AP214/AP242) is the interchange format that matters
for a Fusion-class tool.

- An in-house kernel needs its own STEP translator, which is two pieces:
  (a) an EXPRESS-schema parser and entity graph (mechanical work, can be
  generated from the schema), and (b) a mapping between STEP geometry and
  our types. Because our geometry set (lines, conics, planes, quadrics,
  tori, B-spline and rational B-spline curves and surfaces, surfaces of
  revolution and extrusion, offset surfaces) mirrors STEP's own entity set,
  mapping is mostly one-to-one and lossless.
- The hard part of import is not parsing but **healing**: real files have
  gaps between edges and faces, inconsistent orientation, wrong or missing
  pcurves, tolerances of 1e-3 mm, and sliver faces. This is what OCCT's
  `ShapeFix`/`ShapeHealing` packages exist for. Our tolerance model (rule 1)
  is designed so imported data can stay tolerant instead of being rejected.
- Assemblies, colours, names and PMI (AP242) need a product-structure
  layer above the kernel (the `io` and `model` crates), not in it.
- With OCCT, all of this is available immediately through
  `STEPControl`/`STEPCAFControl`, which is the strongest argument for it.
  The recommendation below uses OCCT as the reference for STEP round-trip
  testing for exactly that reason.

## Decision

**Option 5: our own Rust kernel is the product, and OCCT is a test-only
oracle behind a feature flag.** The prior going into this ADR was option 5,
and the evidence confirms it rather than overturning it:

- Option 2 was the serious contender. Running truck's own code showed that
  its booleans fail on exactly the coplanar, touching and tangent cases a
  feature tree produces constantly. It can't build on its own boolean
  results, and it has no basis for persistent naming. Fixing those means
  replacing its topology, booleans and math types, which is a rewrite, so
  we port its geometry algorithms instead of forking.
- Option 3 is shut down and never had booleans or NURBS.
- Option 4 is the most capable by far, but it makes the core of the product
  C++. It brings LGPL obligations, a 46-minute C++ build and a 33 MB binary. It goes against
  what the user asked for. Its strengths (mature booleans, fillets and STEP)
  are exactly what an oracle needs, so it gets that job.

### Kernel trait sketch

`c360-kernel` already defines `ModelingKernel` with `extrude` and `boolean`
(see the scaffold). The trait grows into the shape below. Design rules:

- **Object-safe.** No generics and no associated types, so the app holds an
  `Arc<dyn ModelingKernel>` and the parity harness holds several.
- **Concrete `c360_topology::Solid` in and out.** The OCCT adapter converts
  at the boundary. That is slower, but the oracle is test-only, and it lets
  both kernels' results be compared in one representation.
- **Pure.** Inputs are borrowed, and outputs are new bodies.
- **History on every operation**, so `c360-model` can implement persistent
  naming the way Fusion's timeline needs.
- **Errors, not panics.** Library code has no `unwrap`. `c360-kernel`
  should deny `clippy::unwrap_used` once it has real code; it does not
  yet.

```rust
// crates/kernel/src/lib.rs (package c360-kernel)
use c360_core_math::{Point3, Tolerance, UnitVector3};
use c360_geometry::{Plane, Curve2};
use c360_topology::{EdgeId, EntityRef, FaceId, Solid, Wire};

pub trait ModelingKernel: std::fmt::Debug + Send + Sync {
    fn name(&self) -> &str;
    /// Which operations this backend implements; the parity harness skips the rest.
    fn capabilities(&self) -> Capabilities;

    // Construction from sketch profiles.
    fn extrude(&self, profile: &Profile, extent: &Extent, tol: Tolerance) -> OpResult;
    fn revolve(&self, profile: &Profile, axis: &Axis, angle: Angle, tol: Tolerance) -> OpResult;
    fn sweep(&self, profile: &Profile, path: &Wire, opts: &SweepOptions, tol: Tolerance) -> OpResult;
    fn loft(&self, sections: &[Profile], opts: &LoftOptions, tol: Tolerance) -> OpResult;

    // Operations on solids.
    fn boolean(&self, op: BooleanOp, target: &Solid, tools: &[Solid], tol: Tolerance) -> OpResult;
    fn fillet(&self, body: &Solid, edges: &[EdgeId], radius: &FilletRadius, tol: Tolerance) -> OpResult;
    fn chamfer(&self, body: &Solid, edges: &[EdgeId], spec: &ChamferSpec, tol: Tolerance) -> OpResult;
    fn shell(&self, body: &Solid, open_faces: &[FaceId], thickness: f64, tol: Tolerance) -> OpResult;
    fn draft(&self, body: &Solid, faces: &[FaceId], neutral: &Plane, angle: Angle, tol: Tolerance) -> OpResult;
    fn offset_faces(&self, body: &Solid, faces: &[FaceId], distance: f64, tol: Tolerance) -> OpResult;

    // Queries.
    fn tessellate(&self, body: &Solid, params: &TessellationParams) -> Result<BodyMesh, KernelError>;
    fn mass_properties(&self, body: &Solid, tol: Tolerance) -> Result<MassProperties, KernelError>;
    fn check(&self, body: &Solid) -> Vec<ValidityIssue>;
}

/// A planar region: outer loop(s) plus holes, in the sketch plane's 2D frame.
/// `c360-model` builds it from a sketch; the kernel never sees sketch constraints.
pub struct Profile {
    pub plane: Plane,
    pub regions: Vec<Region>,
}
pub struct Region {
    pub outer: Vec<ProfileCurve>,
    pub holes: Vec<Vec<ProfileCurve>>,
}
pub struct ProfileCurve {
    pub curve: Curve2,
    /// Stable id of the sketch entity this came from, echoed back in history.
    pub source: SourceTag,
}

pub enum Extent {
    Distance { dir: UnitVector3, distance: f64 },
    Symmetric { dir: UnitVector3, distance: f64 },
    TwoSided { dir: UnitVector3, forward: f64, backward: f64 },
    UpToFace { dir: UnitVector3, body: Solid, face: FaceId },
}

pub type OpResult = Result<OpOutput, KernelError>;

pub struct OpOutput {
    pub solid: Solid,
    pub history: ShapeHistory,
    /// Non-fatal: tolerance grown on an edge, sliver face removed, and so on.
    pub warnings: Vec<KernelWarning>,
}

/// Where every entity of the output came from. `c360-model` turns this into
/// persistent names: a feature's reference to "edge E of body B" is replayed
/// through each downstream operation's history after an upstream edit.
#[derive(Default)]
pub struct ShapeHistory {
    /// Same entity, possibly trimmed or moved: input -> output.
    pub modified: Vec<(EntityRef, EntityRef)>,
    /// New entity created from an input entity or profile curve: a side face from
    /// a profile curve, a fillet face from an edge, a cap from a profile.
    pub generated: Vec<(Origin, EntityRef)>,
    /// Input entities that no longer exist.
    pub deleted: Vec<EntityRef>,
}
pub enum Origin {
    /// Entity of operand `operand` (0 = target, 1.. = tools).
    Input { operand: u16, entity: EntityRef },
    Profile { source: SourceTag },
    Cap { start: bool },
}

#[derive(Debug, thiserror::Error)]
pub enum KernelError {
    #[error("operation not supported by this kernel: {0}")]
    Unsupported(&'static str),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// The algorithm ran and failed; `stage` names where (e.g. "ssi", "classify").
    #[error("{op} failed during {stage}: {reason}")]
    Failed { op: &'static str, stage: &'static str, reason: String, at: Option<Point3> },
    #[error("result is invalid: {0:?}")]
    InvalidResult(Vec<ValidityIssue>),
}
```

`Solid` is the arena B-rep from `c360-topology`. Its `FaceId`/`EdgeId` are
typed indices that are stable within a body value, and `EntityRef` is the
enum over them. Transforms, patterns and mirror are not kernel operations:
`c360-model` applies `Rigid3`/`Transform3` to a `Solid` directly.

Tessellation is part of the kernel trait, not of `render`. Both `c360-render`
and `c360-io` (STL/3MF export) need meshes and may not depend on each other
(see `docs/ARCHITECTURE.md`). An OCCT-produced mesh (`BRepMesh`) also gives
the parity harness a reference.

### First three implementation steps

1. **Geometry and tolerance foundation** (`c360-core-math`,
   `c360-geometry`).
   - `Tolerance` with the constants above, an `Interval` type, and wrappers
     over `robust`'s predicates.
   - Analytic curves and surfaces: line, circle, ellipse, plane, cylinder,
     cone, sphere, torus.
   - B-spline and NURBS curves and surfaces, ported from `truck-geometry`
     with attribution: evaluation and derivatives, knot insertion and
     removal, degree elevation, splitting, least-squares fitting.
   - Point projection and inversion, bounding boxes, and a
     `Curve2`/`Curve3`/`Surface` enum family that is closed (no generics at
     the API).
   - Property tests for parameterisation invariants (evaluate after
     `insert_knot` equals evaluate before, and so on).
2. **Topology, primitive features and the viewport path** (`c360-topology`,
   `c360-kernel`).
   - Arena B-rep with typed ids, per-entity tolerances and `validate()`.
   - `RustKernel` implementing `extrude` and `revolve` of `Profile`s with
     full `ShapeHistory`, and the tessellator described above.
   - Exit criterion: sketch, then extrude, then see it in the viewport, then
     export a watertight STL, end to end.
3. **Booleans v1 and the oracle harness** (`c360-kernel`, new
   `c360-kernel-occt`, new `c360-kernel-parity`).
   - Booleans for bodies bounded by planes and quadrics, with closed-form
     SSI and explicit coplanar, coincident and tangent handling.
   - The OCCT adapter (B-rep conversion both ways) behind `occt-oracle`.
   - A scenario corpus that runs on both kernels, including every case in
     the truck probe table above.
   - A nightly differential fuzz job.
   - NURBS SSI (subdivision plus marching) follows as step 4, then fillets,
     which will be measured against OCCT case by case.

## Consequences

- The product is pure Rust, builds with `cargo` alone on every platform,
  and has no copyleft code in shipped binaries.
- The kernel is the critical path of the whole project. Booleans and
  fillets will lag OCCT for a long time. The oracle and the corpus make the
  lag visible, as a pass rate per operation, instead of something users
  discover.
- Shape history is designed in from the first operation, which keeps
  persistent naming possible. That would not be true of truck or a plain
  OCCT wrapper.
- We carry a C++ toolchain and an OCCT build in one CI job, not in every
  developer's build.
- Truck code ported into the repository carries Apache-2.0 attribution
  headers and a `NOTICE` entry. Upstream truck fixes are checked
  periodically, as monstertruck does with its `truck-sync.md` process.
- **Re-evaluation trigger.** Suppose that 12 months into kernel work the
  Rust fillet or boolean pass rate on the corpus is still below what a
  Fusion user would accept. Then revisit shipping OCCT for those operations
  only, behind the same trait, dynamically linked to satisfy the LGPL. The
  trait design keeps that door open without committing to it.
