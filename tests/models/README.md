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
