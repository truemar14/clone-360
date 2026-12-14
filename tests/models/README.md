# Reference models

Files the milestone acceptance checks in `docs/roadmap/MILESTONES.md` name.

- `plate.dxf`: a 100 × 60 mm plate with rounded corners (an `LWPOLYLINE` with bulges),
  four holes, a slot (lines and arcs), an elliptical window and a non-uniform `SPLINE` on
  an `Engrave` layer, in millimetres (`$INSUNITS` 4). Hand-written; used by
  `crates/io/tests/sketch_dxf.rs` for the M1 "insert a DXF into a sketch, export a sketch
  to DXF" check.

- `four_bar.c360`: a Grashof crank-rocker linkage (ground 100, crank 30, coupler 90, rocker
  70 mm; bars 8 mm wide, 4 mm thick, stacked in Z) with four revolute joints, assembled
  at a crank angle of 60°. The ground is grounded. Drive or animate `Joint1` (the crank).
- `gearbox.c360`: three gears (pitch discs of radius 10, 30 and 15 mm) on revolute
  joints on a grounded housing, coupled by two reversed motion links (3:1, then 1:2).
  Turning gear 1 by 90° turns gear 2 by −30° and gear 3 by +60°.

Both are built by `crates/io/tests/assembly_models.rs`, which checks that these files
match the code and drives them; rewrite them with `C360_UPDATE_MODELS=1 cargo test -p
c360-io --test assembly_models` after changing the models.

The bracket reference sketch (`sketch_bracket`) is built in code in
`crates/sketch/tests/editing.rs` until the native file format can store sketches.

## Older native files (`legacy/`)

Designs written by earlier milestone builds, kept byte for byte so that
`crates/io/tests/legacy_files.rs` can check every later build still opens and rebuilds
them (the M5 "file format versioning" check). Never rewrite these; a change that breaks
one needs a migration in `c360_io::native::MIGRATIONS`.

- `m2-plate-and-ring.c360`: written by a43c7db (PR #34). A 40 × 20 plate extruded by the
  user parameter `depth` (12 mm) and a ring revolved about Z.
- `m3-drilled-block.c360`: written by 70886fb (PR #44). A 40 × 40 × 10 block with a
  through hole patterned 3 × 2.
- `m3-tray.c360`: written by the fillet/shell/draft work (PR #38). Fillets and a shell;
  its feature 10 already failed in that build.
- `m4-four-bar.c360`: a frozen copy of `four_bar.c360` as written by c02c46e (PR #50).
