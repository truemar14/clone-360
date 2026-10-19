# Open-source landscape

What already exists in Rust (and a few non-Rust references) for CAD kernels,
constraint solving, geometry, rendering, UI and CAM, and what we should do
with each: **depend** on it, **fork** it into our tree, **learn** from it
without linking it, or **avoid** it.

Snapshot date: 2026-10-19. Licenses, versions and release dates come from the
crates.io API; stars and archive status from the GitHub repository pages.
Star counts are rounded. *Unverified* marks claims we could not confirm from
a primary source; many 2026 projects make large claims that need hands-on
testing before we rely on them.

## Recommendation

1. **Kernel: own the API, start from truck, replace pieces over time.**
   Define our own kernel traits and persistent entity ids in `topology` and
   `kernel` from day one. For the implementation, vendor
   [truck](https://github.com/ricosjp/truck) (Apache-2.0) from its master
   branch into `geometry`, `topology` and `kernel`, cherry-pick fixes from its
   fork [monstertruck](https://github.com/virtualritz/monstertruck)
   (Apache-2.0: better fillets, Result-returning booleans, offsets), and plan
   to rewrite the known weak parts ourselves: booleans (robust predicates and
   exact surface-surface intersection), shell/offset, draft, healing and
   topological naming. truck is the only reasonably complete B-rep stack we
   can link without copyleft, and
   [SolidCraft](https://github.com/bherbruck/solidcraft) already shows a
   usable parametric app can be built on it behind a kernel boundary.
2. **OpenCascade only as an optional, dynamically linked plugin.**
   OCCT 8.0 (LGPL-2.1 with exception) is the only mature open B-rep kernel.
   We use it through `opencascade-rs` as a differential-testing oracle in CI
   and, behind a cargo feature, as a fallback for STEP/IGES translation and
   hard operations during early development. It never becomes a required
   dependency: LGPL plus static Rust linking is awkward, and a C++ toolchain
   on every platform slows everyone down.
3. **Do not write a kernel from scratch on day one.** Fornjot, a well-run
   from-scratch Rust kernel effort, shut down in 2024 with its goals unmet,
   and industry experience is that robust booleans and fillets take years.
   The trait boundary lets us replace truck module by module once we have
   tests that prove a replacement is better.
4. **Write our own sketch constraint solver**, structured like SolidCraft's
   and SolveSpace's (analytic placement and rigid-cluster decomposition, then
   sparse Levenberg-Marquardt/DogLeg, degrees of freedom from the Jacobian
   rank). Use Zoo's `ezpz` (MIT) as a benchmark and fallback.
5. **UI and rendering: egui + eframe + wgpu + winit**, with our own wgpu
   viewport renderer (GPU picking ids, edge overlay, section planes, view
   cube). All four are MIT/Apache, production quality, and first-class on
   Linux (Vulkan/GL, Wayland and X11).
6. **Math: nalgebra (f64) in the modeling crates, glam (f32) in rendering,**
   with conversions at the boundary. Wrap truck's `cgmath` types at the
   kernel boundary and migrate away from them as we take ownership.

---

## B-rep kernels and CAD applications

| Project | What it is | License | Latest / activity | Stars | Maturity | Verdict |
|---|---|---|---|---|---|---|
| [truck](https://github.com/ricosjp/truck) | Pure-Rust NURBS B-rep kernel: geometry, topology, meshing, modeling, booleans (`shapeops`), STEP (`stepio`), wgpu rendering | Apache-2.0 | crates 0.6.0 (2024-09-20); master active to 2026-10 (fillets, offsets, assembly STEP unreleased) | ~1,640 | alpha / early beta | **Fork** (vendor master). Most complete permissive Rust B-rep. Booleans slow and tolerance-sensitive, fillets new, uses unmaintained `cgmath`, one main maintainer, slow releases. |
| [monstertruck](https://github.com/virtualritz/monstertruck) | Active fork of truck: rewritten fillet engine (variable radius, chamfer), T-splines, Result-returning booleans, new mesher, unified `monstertruck-io` | Apache-2.0 | 0.4.1 (2026-09-19) | ~36 | alpha | **Learn / cherry-pick.** Ahead of truck on fillets and I/O, small community, many API renames. |
| [Fornjot](https://github.com/hannobraun/fornjot) | Code-first B-rep kernel | 0BSD | 0.49.0 (2024-03-21); **archived, shut down** | ~2,550 | pre-alpha, dead | **Learn.** Its writing on validation layers, object storage and "reliability over features" is worth adopting. Do not depend. |
| [CADmium](https://github.com/CADmium-Co/CADmium) | Browser CAD on truck (Rust/WASM + Svelte) | **Elastic License 2.0** (not open source) | **archived** | ~1,630 | pre-alpha, dead | **Avoid the code**; UX ideas only. |
| [SolidCraft](https://github.com/bherbruck/solidcraft) | Parametric CAD app in pure Rust: sketches, timeline, assemblies, sheet metal, STEP/IGES/3MF/STL/OBJ; truck behind its own `kernel` crate; egui + wgpu; own solver and tessellator | MIT OR Apache-2.0 | v0.8, very active in 2026-10 | ~2,880 | alpha | **Learn, closely.** Its crate layering (geom, sketch, kernel, render, doc, io, engine, ui) nearly matches ours and proves the approach. License allows borrowing code with attribution. |
| [opencascade-rs](https://github.com/bschwind/opencascade-rs) | Rust bindings (cxx) and a higher-level API over OCCT; `occt-sys` builds OCCT from source | LGPL-2.1 | 0.3.0 (2026-08-24) | ~270 | alpha bindings over production OCCT | **Optional plugin only** (test oracle, STEP/IGES fallback). |
| [cadrum](https://github.com/lzpel/cadrum) | Rust CAD crate with statically linked headless OCCT, native and wasm32 | MIT wrapper, OCCT is LGPL-2.1 | 0.9.0 (2026-10-10) | ~66 | alpha | **Learn** its OCCT build recipe. The wrapper license does not remove OCCT's LGPL obligations. |
| [OCCT](https://github.com/Open-Cascade-SAS/OCCT) | Industrial C++ B-rep kernel: booleans, fillets, offsets, healing, STEP/IGES, OCAF | LGPL-2.1 with OCCT exception | 8.0.0 (2026-05-07) | ~3,030 | production | **Reference and test oracle**, via the plugin above. |
| [FreeCAD](https://github.com/FreeCAD/FreeCAD) | Full parametric CAD on OCCT, Qt, Coin3D | LGPL-2.1 | very active | ~34,500 | production | **Learn**: workbench design, topological naming mitigation, PlaneGCS sketcher. Do not copy code into our tree. |
| [SolveSpace](https://github.com/solvespace/solvespace) | Parametric 2D/3D CAD with its own NURBS kernel and constraint solver | GPL-3.0 | active | ~4,200 | production (narrow scope) | **Learn the published algorithms; avoid the code** (GPL). |
| [Zoo Design Studio / KCL](https://github.com/KittyCAD/modeling-app) | Code-plus-GUI CAD; KCL language interpreter in Rust; geometry computed by Zoo's **proprietary cloud engine** | MIT (app, `kcl-lib` 0.2.192) | very active | ~1,320 | beta, engine closed | **Learn**: language design and "every GUI action edits code". Unusable offline without the closed engine. |
| [kittycad-modeling-cmds](https://crates.io/crates/kittycad-modeling-cmds) | Rust types for Zoo's modeling API | MIT | 0.2.252 (2026-10-16) | – | beta | **Learn**: a catalogue of the operations a modern kernel API exposes. |
| [vcad](https://github.com/ecto/vcad) | B-rep kernel in Rust/WASM with web and desktop apps | Apache-2.0 on GitHub, MIT on crates.io (mismatch) | 0.10.0 (2026-09-10), repo from 2026-01 | ~440 | alpha | **Learn.** Own NURBS crate and STEP parser; young, claims *unverified*. |
| [chili3d](https://github.com/xiangechen/chili3d) | Browser CAD in TypeScript on OCCT/WASM and three.js | AGPL-3.0 | active | ~4,920 | beta | **Avoid code** (AGPL); UX reference only. |
| Plasticity | Artist-oriented NURBS CAD on the proprietary Parasolid kernel | commercial | active | – | production | **Learn UX** (gizmos, direct modeling). |
| [ogeom](https://github.com/gilbertorconde/ogeom-rs) | From-scratch B-rep kernel claiming OCCT-module parity | MIT OR Apache-2.0 | 0.11.5 (2026-10-19), repo from 2026-08 | ~4 | pre-alpha, claims *unverified* | **Watch.** Its OCCT parity checklist is a useful planning artifact. |
| arris | B-rep with tolerance-carrying topology and boolean provenance | MIT OR Apache-2.0 | 0.8.0 (2026-10-13) | *unverified* | pre-alpha | **Learn**: provenance tracking is directly relevant to topological naming. |
| cadcore | Analytic-only B-rep with slotmap arena topology | MIT | 0.1.23 (2026-10-16) | *unverified* | pre-alpha | **Learn** the typed-id arena pattern. |
| nacre, geomcore, axiolid-brep | New 2026 kernels and evaluators | MIT OR Apache-2.0 / MPL-2.0 | 2026-10 | *unverified* | pre-alpha | **Watch.** |
| [brepkit](https://github.com/andymai/brepkit) | B-rep kernel for brepjs | AGPL-3.0-only | 4.2.2 (2026-10-15) | ~10 | alpha | **Avoid** (AGPL). |
| BREP_kernel family | Kernel, app, PLM crates | non-standard license field | 0.10.0 | *unverified* | pre-alpha | **Avoid** until the license is clear. |
| [csgrs](https://github.com/timschmidt/csgrs) | Mesh CSG (BSP trees) with exact-coordinate backends | MIT | 0.20.1 (2025-07-24), repo active | ~260 | beta for mesh CSG | **Learn / maybe depend** for mesh-only CSG. Not B-rep. |
| [Manifold](https://github.com/elalish/manifold) via `manifold3d` | Guaranteed-manifold mesh booleans in C++ (used by OpenSCAD and Blender), Rust bindings | Apache-2.0 (bindings Apache-2.0 OR MIT) | `manifold3d` 0.4.1 (2026-09-09) | ~2,350 | production | **Depend** for mesh booleans: CAM stock simulation, mesh workspace. |
| [boolmesh](https://github.com/komietty/boolmesh) | Pure-Rust mesh booleans inspired by Manifold | MPL-2.0 | 0.2.1 (2026-10-11) | ~32 | alpha | **Depend (optional)** if we want no C++; MPL is fine unmodified. |
| [foxtrot](https://github.com/Formlabs/foxtrot) | Fast STEP viewer: EXPRESS codegen, CDT, trimmed-NURBS triangulation | Apache-2.0 | stale | ~340 | experimental | **Learn** its triangulation and codegen. |

Many more 2026 Rust CAD projects exist (Oblikovati, cadrs, QymCAD, dslcad and
others in community lists such as
[awesome-cad](https://github.com/mlightcad/awesome-cad) and
[curated-code-cad](https://github.com/Irev-Dev/curated-code-cad)); none is
mature enough to change the plan.

## Sketch constraint solvers

| Project | What it is | License | Latest | Maturity | Verdict |
|---|---|---|---|---|---|
| [ezpz](https://github.com/KittyCAD/ezpz) | Geometric constraint solver used in Zoo Design Studio | MIT | 0.2.29 (2026-08-05) | beta, in production use | **Depend or learn**: strongest permissive Rust option; benchmark and fallback for ours. |
| SolidCraft's solver | Analytic placement, rigid-cluster decomposition (Owen 1991, Fudos and Hoffmann 1997), then Levenberg-Marquardt; DOF from Jacobian rank | MIT OR Apache-2.0 | 2026 | alpha | **Learn**: the architecture to follow. |
| PlaneGCS (FreeCAD) | DogLeg/LM/BFGS/SQP solver with the full sketcher constraint set, including B-splines | LGPL-2.1-or-later | npm 1.3.0 (2026-10-05) | production inside FreeCAD | **Learn** the constraint catalogue and solver notes; no Rust bindings, LGPL C++. |
| `slvs` (SolveSpace wrapper) | Rust wrapper for the SolveSpace solver | GPL-3.0 | 0.6.0 (2023) | stale | **Avoid.** |
| arael-sketch-solver, sketch-solver, acs-solver, constraint-solver | Small 2026 solvers | MIT / MIT OR Apache-2.0 | 2026 | pre-alpha / alpha | **Watch.** |

## Curves, surfaces, math and computational geometry

| Crate | Role for us | License | Latest | Maturity | Verdict |
|---|---|---|---|---|---|
| [nalgebra](https://crates.io/crates/nalgebra) | f64 linear algebra, decompositions | Apache-2.0 | 0.35.0 (2026-05-24) | production | **Depend** (`core-math`, `geometry`, `sketch`) |
| [glam](https://crates.io/crates/glam) | f32 SIMD math for rendering | MIT OR Apache-2.0 | 0.34.1 (2026-10-06) | production | **Depend** (`render`, `ui`) |
| cgmath | truck's math types | Apache-2.0 | 0.18.0 (2021) | unmaintained | **Avoid** in new code; wrap at the truck boundary. |
| [curvo](https://github.com/mattatz/curvo) | NURBS curves and surfaces: interpolation, loft, sweep, intersections, closest point | MIT | 0.3.3 (2026-10-19) | beta-ish | **Learn / depend** in `geometry` where it beats the truck code. |
| [kurbo](https://crates.io/crates/kurbo) | 2D Béziers, arcs, offsets, text outlines | Apache-2.0 OR MIT | 0.13.1 (2026-05-13) | production | **Depend** (`sketch` text, drawings) |
| [lyon](https://crates.io/crates/lyon) | 2D path tessellation | MIT OR Apache-2.0 | 1.0.19 (2026-03-08) | production | **Depend** (`render`: sketch fills, drawings) |
| [parry3d-f64](https://crates.io/crates/parry3d-f64) | BVH, ray casts, distance and interference queries | Apache-2.0 | 0.31.1 (2026-09-18) | production | **Depend** (picking, interference, CAM collision) |
| [robust](https://crates.io/crates/robust) | Exact geometric predicates | MIT OR Apache-2.0 | 1.2.0 (2025-05) | production | **Depend** (`geometry`, booleans) |
| [spade](https://crates.io/crates/spade) | Constrained Delaunay triangulation | MIT OR Apache-2.0 | 2.15.1 (2026-03) | production | **Depend** (face tessellation) |
| [i_overlay](https://crates.io/crates/i_overlay) | 2D polygon booleans and offsets | MIT OR Apache-2.0 | 9.1.0 (2026-10-14) | production | **Depend** (sketch regions, CAM) |
| clipper2 / clipper2-rust | 2D polygon clipping | MIT OR Apache-2.0 / BSL-1.0 | 0.6.0 / 1.2.0 | production / beta | alternatives to `i_overlay` |
| rapier3d | Physics engine | Apache-2.0 | 0.36.1 (2026-10-10) | production | **Optional** for contact sets and motion studies. |
| opensubdiv-petite | Wrapper over parts of Pixar OpenSubdiv | Apache-2.0 | 0.3.1 (2026-05-14) | alpha | **Optional** for the Form (subdivision) workspace. |

## UI and rendering

| Crate | License | Latest | Stars | Maturity | Verdict |
|---|---|---|---|---|---|
| [wgpu](https://github.com/gfx-rs/wgpu) | MIT OR Apache-2.0 | 30.0.1 (2026-08-22) | ~18,300 | production | **Depend.** Vulkan, Metal, DX12, GL, WebGPU. |
| [winit](https://crates.io/crates/winit) | Apache-2.0 | 0.30.13 stable (2026-03-02) | – | production | **Depend** (Wayland and X11). |
| [egui / eframe](https://github.com/emilk/egui) | MIT OR Apache-2.0 | 0.37.0 (2026-10-15) | ~31,600 | production for tools | **Depend (chosen).** Fast iteration, `egui_dock` for docking, proven in SolidCraft and rerun. Less native look. |
| [iced](https://github.com/iced-rs/iced) | MIT | 0.14.0 (2025-12-07) | ~31,800 | beta | Viable alternative; slower releases, fewer dense-tool widgets. |
| [slint](https://github.com/slint-ui/slint) | GPL-3.0-only OR Slint royalty-free / commercial | 1.18.1 (2026-09-21) | ~24,200 | production | Second choice; its free license is not OSI-approved. |
| [bevy](https://github.com/bevyengine/bevy) | MIT OR Apache-2.0 | 0.20.0 (2026-10-08) | ~49,000 | beta, frequent breaking releases | **Avoid** as the app framework. |
| three-d | MIT | 0.19.0 (2026-04-17) | ~1,680 | beta | GL only; **learn**. |
| vello | Apache-2.0 OR MIT | 0.11.0 (2026-10-02) | – | beta | **Optional** GPU 2D renderer for drawings. |
| truck-platform / truck-rendimpl | Apache-2.0 | 0.6.0 (2024-09) | – | alpha | **Learn** its B-rep wgpu shaders. |

## CAM building blocks

| Project | What it is | License | Latest | Verdict |
|---|---|---|---|---|
| [cavalier_contours](https://github.com/jbuckmccready/cavalier_contours) | 2D polyline offsets with arcs, booleans | MIT OR Apache-2.0 | 0.9.0 (2026-08-20) | **Depend** for 2D pocket, contour and adaptive offsets. |
| [OpenCAMLib](https://github.com/aewallin/opencamlib) | C++ drop-cutter, push-cutter and waterline for 3D toolpaths | LGPL-2.1 | active-ish | **Learn** the algorithms (well published); reimplement in Rust. |
| boostvoronoi | Boost.Polygon Voronoi port | BSL-1.0 | 0.12.1 (2025-12) | **Depend** for V-carve and medial-axis toolpaths. |
| centerline, linestring | Medial axis and polyline utilities | MIT OR Apache-2.0 | 2025-12 | **Depend / learn.** |
| [gcode](https://crates.io/crates/gcode) | no_std G-code parser | MIT OR Apache-2.0 | 0.7.0 (2026-04-02) | **Depend** for backplot and verification. |
| manifold3d / boolmesh | Mesh booleans | see above | – | **Depend** for stock-removal simulation (dexel or voxel models later). |
| cutrail | Material-removal simulation | Apache-2.0 | 0.1.1 (2026-10-17) | **Watch.** |
| hronn, chipbreaker, krakel | Toolpath and verification experiments | AGPL / GPL / LGPL | 2025-2026 | **Avoid** (copyleft); ideas only. |
| meshlib bindings | Mesh booleans and offsets | non-standard (dual non-commercial/commercial, *unverified*) | 3.1.4 | **Avoid.** |

## License policy

The project is `MIT OR Apache-2.0`. For dependencies:

- **Allowed:** MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, 0BSD,
  BSL-1.0, Unicode-3.0.
- **Allowed unmodified:** MPL-2.0 (file-level copyleft; changes to MPL files
  must be published under MPL, our own files keep their license).
- **Optional plugin only:** LGPL-2.1/3.0 (OCCT, opencascade-rs). It must be
  behind a cargo feature, off by default, shipped as a dynamically linked
  library so users can relink, and never copied into our crates.
- **Never:** GPL, AGPL, Elastic License, "non-standard" or missing license
  fields. We don't link them, vendor them, or copy code from them; reading
  their published papers and docs is fine.
- Enforce this in CI with `cargo-deny` (license and advisory checks) once the
  workspace exists.

## Sources

- crates.io API pages (`https://crates.io/api/v1/crates/<name>`) for every crate named above, read 2026-10-19
- https://github.com/ricosjp/truck, https://github.com/ricosjp/truck/commits/master, https://raw.githubusercontent.com/ricosjp/truck/master/CHANGELOG.md
- https://github.com/virtualritz/monstertruck
- https://github.com/hannobraun/fornjot
- https://github.com/CADmium-Co/CADmium
- https://github.com/bherbruck/solidcraft
- https://github.com/bschwind/opencascade-rs, https://github.com/lzpel/cadrum
- https://github.com/Open-Cascade-SAS/OCCT, https://occt3d.com/news/occt3d-open-source-8-0-is-released/
- https://github.com/FreeCAD/FreeCAD, https://github.com/solvespace/solvespace
- https://github.com/KittyCAD/modeling-app, https://github.com/KittyCAD/ezpz, https://github.com/KittyCAD/documentation/blob/main/content/research/zoo-cad-engine-overview.mdx
- https://github.com/ecto/vcad, https://github.com/xiangechen/chili3d, https://github.com/gilbertorconde/ogeom-rs, https://github.com/andymai/brepkit, https://github.com/YATSKOVSKYI/cadcore
- https://github.com/elalish/manifold, https://github.com/komietty/boolmesh, https://github.com/timschmidt/csgrs, https://github.com/Formlabs/foxtrot, https://github.com/mattatz/curvo
- https://github.com/Salusoft89/planegcs
- https://github.com/aewallin/opencamlib, https://github.com/jbuckmccready/cavalier_contours, https://raw.githubusercontent.com/Michael-F-Bryan/gcode-rs/master/README.md
- https://github.com/emilk/egui, https://github.com/iced-rs/iced, https://github.com/slint-ui/slint, https://raw.githubusercontent.com/slint-ui/slint/master/LICENSE.md, https://github.com/bevyengine/bevy, https://github.com/gfx-rs/wgpu, https://github.com/asny/three-d, https://github.com/dimforge/parry
- https://github.com/mlightcad/awesome-cad, https://github.com/Irev-Dev/curated-code-cad, https://www.libhunt.com/l/rust/topic/cad
- https://zenve3d.com/blog/choosing-a-geometry-kernel
