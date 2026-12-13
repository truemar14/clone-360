# File formats

Which formats the application reads and writes, in what order, and which Rust
crates we build on. Crate facts (license, latest version, release date) come
from the crates.io API on 2026-10-19; anything not confirmed from a primary
source is marked *unverified*. Every dependency must be compatible with the
project license (`MIT OR Apache-2.0`); see [LANDSCAPE.md](LANDSCAPE.md#license-policy)
for the policy.

All format code lives in the `io` crate. Formats that need an exact B-rep
(STEP, IGES, native) go through the `kernel`/`topology` types; mesh formats go
through a shared triangle-mesh type.

## Summary

| Format | Direction | Priority | Milestone | Build on | License of dependency |
|---|---|---|---|---|---|
| Native project (`.c360`, working name) | read/write | P0 | M0 (empty), M1+ (full) | `serde`, `serde_json`, `postcard`, `zip` | MIT OR Apache-2.0 / MIT |
| STEP AP214 and AP242 (also read AP203) | read/write | P0 | M3 | our own Part 21 parser/writer and entity mapping (`c360-step`) | none |
| STL (binary and ASCII) | read/write | P0 | M2 | `stl_io` | MIT |
| DXF (sketches, flat patterns, drawings) | read/write | P0 | M1 | `dxf` (ixmilia) | MIT |
| 3MF | read/write | P1 | M3 | `threemf` (extended) or `lib3mf` | 0BSD / MIT |
| OBJ | read/write | P1 | M3 | `tobj` (read), own writer | MIT |
| SVG | read (sketch), write (sketch, drawing) | P1 | M5 | `usvg` (read), `svg` (write) | Apache-2.0 OR MIT |
| PDF | write (drawings) | P1 | M5 | to be chosen (`printpdf`, `krilla` or via `vello`/`svg`) | to be checked at M5 |
| G-code | write (posts), read (backplot) | P1 | M6 | own post framework, `gcode` parser | MIT OR Apache-2.0 |
| IGES 5.3 | read/write | P2 | after M6 | own writer, `cadmpeg-codec-iges` reader | Apache-2.0 |
| glTF 2.0 / GLB | write (read later) | P2 | after M6 | `gltf`, `gltf-json` | MIT OR Apache-2.0 |
| PLY | read | P2 | after M6 | `ply-rs-bw` | MIT |
| DWG | read/write | P2 | after M6 | `acadrust` | MPL-2.0 |
| Fusion `.f3d` / `.f3z` | read only, optional | P2 | after M6 | `cadmpeg-codec-f3d` behind an opt-in feature | Apache-2.0 |
| Parasolid `.x_t`/`.x_b`, ACIS `.sat`/`.sab` | read only, optional | P3 | later | `cadmpeg` codecs / OCCT plugin | Apache-2.0 / LGPL-2.1 (plugin) |
| Gerber / Excellon | write | P3 | with Electronics, if ever | `gerber-types`, own Excellon writer | MIT OR Apache-2.0 |
| CATIA, NX, SOLIDWORKS, Creo, Inventor, Solid Edge | none | P3 | not planned | proprietary; users exchange through STEP | n/a |

Fusion itself imports and exports a long list of formats; see Autodesk's
[supported file formats](https://help.autodesk.com/view/fusion360/ENU/?guid=TPD-SUPPORTED-FILE-FORMATS)
and [export options](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Export-format-options-for-Fusion-360.html).
The table above covers what matters for a mechanical design and manufacturing
workflow; proprietary CAD formats are reached through STEP.

---

## Fusion's native format (`.f3d`, `.f3z`) is proprietary

`.f3d` is Fusion's only format that keeps the parametric timeline, and
Autodesk has never published a specification. Its
[own help](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/How-to-export-a-design-in-Fusion-360.html)
describes it only as the archive format, and Autodesk staff have told users
the format is closed and to use the API instead
([forum thread](https://forums.autodesk.com/t5/fusion-design-validate-document/file-format-specification-for-f3d/td-p/5804681)).

What is publicly known comes from clean-room reverse engineering by the
[cadmpeg](https://github.com/cadmpeg/cadmpeg) project
([f3d notes](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md),
CC-BY-4.0): an `.f3d` is a ZIP archive holding Autodesk ShapeManager (an ACIS
fork) B-rep blobs, design and metadata record streams, T-spline cages,
appearance assets, previews and external-reference tables.

Plan:

1. **STEP AP242 is the supported path from Fusion.** Users export STEP from
   Fusion (available on every Fusion license, including Personal) and import
   it here. This carries exact geometry, assembly structure, names and colors,
   but not the timeline.
2. **Optional `.f3d` import, after v1.** `cadmpeg-codec-f3d` (Apache-2.0,
   0.6.2, 2026-10-19, alpha) decodes the container, the B-rep and part of the
   design history. We would ship it behind an opt-in cargo feature so the core
   build carries no reverse-engineering legal risk, import geometry first and
   timeline features only where they map cleanly, and label the result as
   best-effort.
3. **We never write `.f3d`.** There is no supported way to produce files Fusion
   will trust, and promising round-trips would mislead users.

---

## Native project format

Our own format must be open, documented in this repository, stable across
versions, and pleasant to keep in git. Working extension `.c360`, renamed when
the product is named.

**Status:** schema 1 is implemented in `crates/io/src/native.rs` and used by
File, New/Open/Save/Save As in the app (December 2026). The layout below is
what schema 1 writes; entries marked *planned* are reserved names that later
schemas fill in.

```
model.c360  (ZIP, deflate)
├── manifest.json          format "c360-design", schema, app_version,
│                          document_id, length_unit, design_hash
├── design/
│   ├── document.json      settings, id allocator, and any document field
│   │                      not routed to the files below
│   ├── parameters.json    user and model parameters and expressions
│   ├── timeline.json      features (sketches included) by id, timeline
│   │                      order, rollback marker
│   ├── components.json    component tree, occurrences
│   ├── naming.json        user-assigned body names; persistent face/edge/
│   │                      vertex maps (planned)
│   └── sketches/*.json    planned: sketches split out of timeline.json
├── brep/*.bin             exact B-rep cache (postcard), optional
├── mesh/*.bin             display tessellation cache (postcard), optional
├── cam/*.json             setups, tools, operations (M6, planned)
├── drawings/*.json        sheets, views, annotations (M5, planned)
└── thumbnails/preview.png planned
```

How schema 1 is written and read:

- The records are the `c360_model::DocumentData` serde form, split by
  top-level field. A field the model adds later lands in
  `design/document.json` automatically; reading merges every top-level
  `design/*.json` back into one object, and a field that appears in two
  records is an error.
- JSON keeps struct fields in declaration order (`serde_json` with
  `preserve_order`), is pretty-printed, and every entry has a fixed
  timestamp, so the same design always produces the same bytes.
- `design_hash` is 64-bit FNV-1a over each record's path and bytes. A cache
  entry is a postcard-encoded envelope whose first field is the hash it was
  computed from; on open, caches whose hash does not match the records are
  dropped and rebuilt.
- `document_id` (128 random bits, hex) is created with the design and kept by
  Save As, so references from other designs survive moves and renames.
- Saves are atomic: the archive is written to a temporary file beside the
  target, flushed, and renamed over it.
- Opening checks the timeline (every listed feature defined, no duplicates,
  marker in range), repairs an id counter that a hand edit left too low, and
  caps decompressed sizes so a hostile archive cannot exhaust memory.
- A file whose schema is newer than the app is refused with a message naming
  the version that wrote it. Older schemas run through `MIGRATIONS`, one
  function per schema step operating on the JSON records.

Rules:

- The JSON under `design/` is the source of truth. Opening a file must be
  able to rebuild everything from it alone; caches only speed up opening and
  are checked by content hash.
- Every schema change bumps `manifest.json` and ships a migration. Files from
  any released version must open in every later version (an M5 acceptance
  item).
- Multi-file assemblies reference other `.c360` files by relative path plus
  document id and version, so a project folder can be moved or committed to
  git intact.
- A single-file SQLite container (`rusqlite`, MIT, bundling public-domain
  SQLite) stays an option for very large assemblies or incremental saves; we
  decide after measuring at M4.
- CRDT-based collaborative editing (`automerge` or `yrs`, both MIT) is a
  post-v1 topic and should not shape the v1 format beyond keeping stable ids.

| Crate | Role | License | Latest |
|---|---|---|---|
| `serde` | derive base | MIT OR Apache-2.0 | 1.0.229 (2026-07-18) |
| `serde_json` | manifest and design records | MIT OR Apache-2.0 | 1.0.154 (2026-10-11) |
| `ron` | alternative human-readable encoding | MIT OR Apache-2.0 | 0.12.2 (2026-06-22) |
| `postcard` | compact binary with a stable spec, for B-rep cache | MIT OR Apache-2.0 | 1.1.3 (2025-07-24) |
| `rkyv` | zero-copy mesh cache, if load time demands it | MIT | 0.8.18 (2026-08-05) |
| `zip` | container | MIT | 9.0.5 (2026-10-17) |
| `rusqlite` | alternative container | MIT | 0.40.2 (2026-08-08) |
| ~~`bincode`~~ | do not use: 3.0.0 is a tombstone release and development has stopped | MIT | 3.0.0 (2025-12-16) |

---

## STEP (ISO 10303-21; AP203, AP214, AP242)

STEP is the most important exchange format: it is how users move parts in
and out of Fusion, SOLIDWORKS, Onshape, FreeCAD and every other CAD system.
We read AP203, AP214 and AP242 and write AP214 and AP242 (AP242 as default).

| Crate | License | Latest | Read/write | Maturity | Use |
|---|---|---|---|---|---|
| `step-p21` (virtualritz) | Apache-2.0 | 0.1.1 (2026-08-18) | Part 21 R/W | alpha | **Part 21 layer** (fork of ruststep with real-world syntax fixes) |
| `ruststep` + `espr` (ricosjp) | Apache-2.0 | 0.4.0 (2024-09-20) | R/W, code generated from EXPRESS | alpha, README says not for production | alternative Part 21 layer |
| `truck-stepio` | Apache-2.0 | 0.3.0 (2024-09-20), master newer | R geometry/shells/solids, W shapes; master adds assemblies | alpha/beta | **fork the entity mapping** into `io` |
| `monstertruck-io` | Apache-2.0 | 0.4.1 (2026-09-19) | STEP R/W with seam healing | alpha | source of patches |
| `step-io` (elgar328) | MIT OR Apache-2.0 | 0.2.5 (2026-10-03) | R many APs, W AP242 | alpha | compare / borrow ideas |
| `cadmpeg-codec-step` | Apache-2.0 | 0.6.2 (2026-10-19) | R/W AP203/214/242 to its own IR | alpha | CI cross-check oracle |
| OCCT via `opencascade-rs` / `cadrum` | LGPL-2.1 (OCCT) | 0.3.0 / 0.9.0 | full R/W incl. colors, assemblies, PMI | production (OCCT 8.0) | optional dynamically linked plugin and test oracle only |
| `openbim-step` | AGPL-3.0-or-later | 0.11.0 | Part 21 | – | avoid |

Plan: own the translator. Parse with `step-p21`, map a curated entity subset
(units, geometry, topology, product structure and assembly, colors and layers,
names) to our B-rep, and test against the NIST CAx-IF test models, files
exported from Fusion, FreeCAD and Onshape, and OCCT's output. AP242 PMI
(semantic GD&T) is P2.

### As built (December 2026)

The translator is our own crate, `c360-step` (no third-party STEP dependency): a
streaming Part 21 parser and writer (`p21`), the entity mapping to a neutral B-rep
exchange model (`read`, `write`, `brep`), and conversion to and from kernel solids
(`topo`, with seam healing in `heal`).

- Read: AP203, AP214, AP242. Products and names, assemblies (NAUO with
  `ITEM_DEFINED_TRANSFORMATION`, `MAPPED_ITEM`), units (SI prefixes, inch, foot,
  degree), surface colours (`STYLED_ITEM`), manifold and faceted B-reps, voids, shell
  based surface models. Geometry: lines, circles, ellipses, B-spline curves and
  surfaces (rational, unclamped and periodic knot vectors are clamped), planes,
  cylinders, cones, spheres, tori, surfaces of linear extrusion and revolution (mapped
  to analytic surfaces when they are one), trimmed and surface curves.
- STEP has no parameter-space curves; every coedge on a curved face gets a p-curve fitted
  from projected samples, and faces that other systems write without seams (full
  spheres and tori, cylinder bands, caps, spheres with holes) get seams first.
- Write: AP242 (default) or AP214, in mm, µm, cm, m, inch or foot; one product with one
  manifold solid per body; colours and assemblies are supported by the writer.
- In the app: File › Import STEP adds an `Import` timeline feature that keeps the
  bodies as STEP text inside the design (regenerated from it, so the `.c360` file does
  not depend on the original); File › Export offers STEP (AP242) and STEP (AP214).
  Both default to Z up (rotated to and from the app's Y up), with Y up available.
- Not yet: PMI, layers, OFFSET_CURVE/OFFSET_SURFACE, colours and assembly structure of
  imported files inside a design (bodies are flattened into one feature and drawn in the
  default colour), and some faces from files with loose tolerances.

Checked: FreeCAD 1.0.2 reads our STEP of each of 17 test parts and assemblies with the
same volume and area as its own file to 9 significant digits (`tests/step.rs` keeps six
FreeCAD-written fixtures). Onshape and Fusion 360 have not been checked yet (both need
an account).

## STL

| Crate | License | Latest | Read/write | Use |
|---|---|---|---|---|
| `stl_io` | MIT | 0.11.0 (2026-03-15) | R/W binary and ASCII | **use** (about 5M downloads) |
| `nom_stl` | MIT | 0.2.2 (2021) | R | stale |

Export uses our tessellator with Fusion-style refinement settings (low,
medium, high, custom chord and angle tolerance). Import creates a mesh body.

## OBJ

| Crate | License | Latest | Read/write | Use |
|---|---|---|---|---|
| `tobj` | MIT | 4.0.5 (2026-08-02) | R (OBJ + MTL) | **use for import** |
| `obj-rs` | Apache-2.0 OR MIT | 0.7.4 (2024-09-28) | R | alternative |
| `wavefront_obj` | MIT | 11.0.0 (2025-01-08) | R | alternative |

The writer is a few dozen lines and lives in `io`.

## 3MF

| Crate | License | Latest | Read/write | Use |
|---|---|---|---|---|
| `threemf` (hannobraun) | 0BSD | 0.8.0 (2026-03-05) | R/W core mesh model | **start here**, extend for colors, materials, components |
| `lib3mf` (pure Rust port) | MIT | 0.1.6 (2026-03-13) | R/W | alternative |
| `lib3mf-core` | BSD-2-Clause | 0.4.0 (2026-03-04) | R, validation | validation in tests |
| `threemf2` | MIT OR Apache-2.0 | 0.4.1 (2026-08-17) | R/W | alternative |

3MF is the preferred format for 3D printing: it carries units, which STL
does not. If the crates fall short, a writer on `zip` + `quick-xml` is small.

## DXF

| Crate | License | Latest | Read/write | Use |
|---|---|---|---|---|
| `dxf` (ixmilia) | MIT | 0.6.2 (2026-10-03) | R/W ASCII DXF and DXB | **use** for sketch import/export, flat patterns, drawings |
| `acadrust` | MPL-2.0 | 0.6.5 (2026-10-18) | R/W DXF and DWG, R12 to 2018+ | later, mainly for DWG |
| `cadkit` | MIT OR Apache-2.0 | 0.3.4 (2026-10-19) | R DWG/DXF, W DXF | watch |

DXF import maps lines, arcs, circles, ellipses, polylines (with bulges) and
splines into sketch entities, one sketch per file or per layer, as Fusion's
Insert DXF does. Export writes sketch curves, sheet metal flat patterns
(with bend lines on their own layer) and drawing sheets.

## SVG and PDF

| Crate | License | Latest | Role |
|---|---|---|---|
| `usvg` | Apache-2.0 OR MIT | 0.48.1 (2026-08-02) | SVG import into sketches (normalized paths) |
| `svg` | Apache-2.0 OR MIT | 0.18.0 (2024-09-27) | SVG export of sketches and drawings |
| `resvg` | Apache-2.0 OR MIT | 0.48.1 (2026-08-02) | raster thumbnails |

PDF export for drawings is needed at M5; the library choice is deferred to
then and must meet the license policy.

## G-code and post processors

| Crate | License | Latest | Role |
|---|---|---|---|
| `gcode` (Michael-F-Bryan) | MIT OR Apache-2.0 | 0.7.0 (2026-04-02) | parse G-code for backplot and verification |

Fusion's post processors are JavaScript `.cps` files run on Autodesk's own
engine ([post processing overview](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-POST-PROCESSING-OVERVIEW.htm)).
We will write our own post framework in `cam`, with posts for LinuxCNC, GRBL,
Fanuc and Haas at M6 and Marlin/Klipper for FFF later. Whether posts are
scripts (Rhai, Lua or JavaScript through an embedded engine) or declarative
templates is an M6 design decision.

## IGES 5.3

No mature Rust IGES crate exists. `cadmpeg-codec-iges` (Apache-2.0, 0.6.2)
decodes IGES; its write support is *unverified*. Plan: write our own IGES 5.3
writer (manifold solid B-rep entities 186/514/510/508/504/502 plus curve
entities), read through `cadmpeg-codec-iges` plus our sewing, and fall back to
the optional OCCT plugin. P2, because STEP covers almost every modern workflow.

## glTF, PLY

| Crate | License | Latest | Role |
|---|---|---|---|
| `gltf` + `gltf-json` | MIT OR Apache-2.0 | 1.4.1 (2024-05-10) | glTF/GLB export for web viewers and AR |
| `ply-rs-bw` | MIT | 4.0.1 (2026-07-24) | PLY import (scans) for the mesh workspace |

## DWG

| Crate | License | Latest | Notes |
|---|---|---|---|
| `acadrust` | MPL-2.0 | 0.6.5 (2026-10-18) | R/W DWG (claimed); MPL is fine as an unmodified dependency |
| `cadkit-dwg` | MIT OR Apache-2.0 | 0.3.4 (2026-10-19) | clean-room reader, very new |
| LibreDWG and its bindings | GPL-3.0-or-later | – | avoid |

DWG matters only for drawing exchange with AutoCAD users; DXF covers that
first.

## Gerber and Excellon

Only relevant if an electronics workflow is ever added (P3). `gerber-types`
and `gerber_parser` (MIT OR Apache-2.0) cover Gerber; Excellon would need a
small writer of our own. The likelier path is interoperating with KiCad
through STEP and IDF/IDX rather than generating fabrication files ourselves.

---

## Test corpus

`tests/models/` (introduced at M1, see [MILESTONES.md](MILESTONES.md)) holds
small reference files we create ourselves. Large third-party corpora (NIST
CAx-IF STEP files, ABC dataset samples, OCCT test data) are downloaded by a CI
script rather than committed, after checking each source's license.

## Sources

- crates.io API pages for every crate named above (`https://crates.io/api/v1/crates/<name>`), read 2026-10-19
- https://help.autodesk.com/view/fusion360/ENU/?guid=TPD-SUPPORTED-FILE-FORMATS
- https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/File-formats-supported-by-Fusion-360.html
- https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Export-format-options-for-Fusion-360.html
- https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/How-to-export-a-design-in-Fusion-360.html
- https://forums.autodesk.com/t5/fusion-design-validate-document/file-format-specification-for-f3d/td-p/5804681
- https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-POST-PROCESSING-OVERVIEW.htm
- https://github.com/cadmpeg/cadmpeg, its `docs/formats/f3d.md`, `docs/format-support.md` and `LEGAL.md`
- https://github.com/ricosjp/ruststep
- https://raw.githubusercontent.com/ricosjp/truck/master/CHANGELOG.md
- https://raw.githubusercontent.com/virtualritz/monstertruck/master/README.md
- https://raw.githubusercontent.com/elgar328/step-io/main/README.md
- https://github.com/ixmilia/dxf-rs
- https://raw.githubusercontent.com/hakanaktt/acadrust/main/README.md
- https://raw.githubusercontent.com/hannobraun/3mf-rs/main/README.md
- https://raw.githubusercontent.com/Michael-F-Bryan/gcode-rs/master/README.md
- https://crates.io/api/v1/crates/bincode/3.0.0/readme
- https://github.com/bschwind/opencascade-rs/releases
- https://github.com/lzpel/cadrum
- https://occt3d.com/news/occt3d-open-source-8-0-is-released/
