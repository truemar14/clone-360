# Reference models

Files the milestone acceptance checks in `docs/roadmap/MILESTONES.md` name.

- `plate.dxf`: a 100 × 60 mm plate with rounded corners (an `LWPOLYLINE` with bulges),
  four holes, a slot (lines and arcs), an elliptical window and a non-uniform `SPLINE` on
  an `Engrave` layer, in millimetres (`$INSUNITS` 4). Hand-written; used by
  `crates/io/tests/sketch_dxf.rs` for the M1 "insert a DXF into a sketch, export a sketch
  to DXF" check.

The bracket reference sketch (`sketch_bracket`) is built in code in
`crates/sketch/tests/editing.rs` until the native file format can store sketches.
