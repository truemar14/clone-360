# Architecture

Clone 360 is a Cargo workspace of layered crates. Each layer has one responsibility and a
public API that the layers above it build on.

## Dependency direction

```
core-math
  └─► geometry
        ├─► topology ─┬─► kernel ─┐
        │             └─► step ───┤
        └─► sketch ───────────────┴─► model
                                     ├─► io ─────────────┐
                                     ├─► render ─► ui ───┼─► app
                                     └─► cam (stub) ─────┘
```

Read `A ─► B` as "B depends on A". Every crate may also use anything further left on its path (e.g. `model` uses `core-math` directly). In words:

| Layer | Crate (`crates/…`) | May depend on |
|---|---|---|
| 0 | `core-math` | external math only (`nalgebra`, `robust`) |
| 1 | `geometry` | `core-math` |
| 2 | `topology` | `core-math`, `geometry` |
| 2 | `sketch` | `core-math`, `geometry` |
| 3 | `kernel` | layers 0–2 except `sketch` |
| 3 | `step` | `core-math`, `geometry`, `topology` |
| 4 | `model` | layers 0–3 |
| 5 | `io`, `render`, `cam` | layers 0–4 |
| 6 | `ui` | layers 0–5 except `io`/`cam` until needed |
| 7 | `app` | anything |

### The rule

**A crate never depends on a crate in the same or a higher layer**, with one documented
exception: `ui` (layer 6) uses `render` (layer 5). Concretely:

- `geometry` knows nothing about B-rep topology; `topology` knows nothing about modeling
  operations; `kernel` knows nothing about the feature tree or the document.
- `model` knows nothing about files, GPUs or widgets.
- `io`, `render` and `cam` do not depend on each other. Anything two of them need (such as
  triangle meshes from tessellation) is produced below them, in `kernel`.
- Only `app` is allowed to know about every crate.

If a lower crate seems to need something from a higher one, the type belongs lower, or the
lower crate should define a trait that the higher crate implements. Reviewers reject PRs
that add an upward edge to the dependency graph.

## Crate responsibilities

- **core-math**: `f64` points, vectors, matrices, rigid (`Rigid3` = `Isometry3`) and affine
  (`Transform3` = `Affine3`) transforms, `Tolerance`, and exact orientation predicates.
- **geometry**: parametric curves (line, arc, ellipse, NURBS) and surfaces (plane, cylinder,
  cone, sphere, torus, NURBS). Evaluation, derivatives, projection. No topology.
- **topology**: the B-rep graph (vertex, edge, loop, face, shell, solid) stored in arenas and
  addressed by typed ids; validity checks and Euler operators.
- **sketch**: 2D entities, constraints, and the `ConstraintSolver` trait.
- **kernel**: modeling operations (extrude, revolve, sweep, loft, booleans, fillet, chamfer,
  shell) behind the `ModelingKernel` trait. Everything above uses the trait, so the
  implementation can be replaced or run side by side with another kernel for testing.
  Also owns **tessellation** (B-rep → `f64` triangle mesh with chordal/angular tolerance),
  because both `io` (STL/3MF export) and `render` consume meshes and neither may depend on
  the other.
- **step**: STEP (ISO 10303-21; AP203, AP214, AP242) reading and writing of exact
  geometry: the Part 21 syntax, the entity mapping to a neutral B-rep exchange model, and
  conversion between that model and `topology` solids. It sits below `model` because an
  imported STEP body is kept inside the design as STEP text (`ImportPayload::Step`) and
  regenerated from it; `io` wraps it as its STEP importer/exporter.
- **model**: the parametric document: feature timeline, parameters/expressions, persistent
  naming, components/assemblies, command-based undo/redo.
- **io**: STEP (through `step`), STL, OBJ, 3MF and DXF behind `Importer`/`Exporter`, and the
  native `.c360` design format (`c360_io::native`), which stores a `model` document.
- **render**: wgpu pipelines for the viewport, upload of kernel-tessellated meshes as `f32`
  GPU buffers, GPU picking. Render does not tessellate.
- **ui**: the egui shell (menus, browser tree, timeline, property panels, viewport widget).
- **cam**: manufacturing (setups, toolpaths, post-processors). Stub for now.
- **app**: the `clone-360` binary; window creation and wiring only.

## Key decisions

### Math library: nalgebra (`f64`) for modeling, glam (`f32`) only in `render`

Decided in `docs/adr/0002`. Summary:

- CAD needs double precision everywhere geometry is computed. glam's `f64` types (`DVec3`
  etc.) have no SIMD acceleration and no matrix decompositions.
- nalgebra provides LU, QR, SVD and Cholesky, which NURBS fitting, surface/surface
  intersection and the sketch constraint solver all need, plus distinct `Point`/`Vector`
  types and proper `Isometry`/`Affine` transforms.
- `render` converts to glam `f32` at the GPU upload boundary (tessellated meshes, camera
  matrices). No crate below `render` depends on glam.
- Sign-critical tests (point side of line/plane) use the `robust` crate's adaptive exact
  predicates through `c360_core_math::predicates`.

### UI toolkit: egui (via eframe)

- Immediate mode suits CAD: tool state (active command, previews, hover highlight,
  in-canvas dimension inputs) stays in plain Rust structs, not a retained widget tree that
  must be kept in sync with the model.
- egui-wgpu lets us draw the 3D viewport with our own wgpu pipelines inside the same frame
  as the UI (a paint callback), with no texture round-trips.
- eframe handles windowing (winit) on Linux X11 and Wayland, Windows and macOS.
- iced was the alternative; it is a good fit for retained, message-driven apps but its
  custom-shader story and docking ecosystem are less mature for a viewport-centric tool.

### Rendering: wgpu

Vulkan on Linux, DX12 on Windows, Metal on macOS, with a GL fallback, from one code path
and WGSL shaders.

### Crate naming

Directories are `crates/<name>`; package names are `c360-<name>` (Rust paths `c360_<name>`)
so generic names like `io` or `model` never collide with `std` or third-party crates.
