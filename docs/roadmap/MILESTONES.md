# Milestones

This document breaks the road from an empty repository to a usable,
Fusion 360-class parametric CAD application into seven milestones, M0 to M6.
Each milestone ends with an **acceptance checklist written for a human tester
using the app**, not for a test runner. Automated tests are expected at every
stage, but a milestone is only done when someone can sit down at a Linux
machine, follow the checklist, and see every item work.

Feature priorities (P0 to P3) and crate ownership come from
[FEATURE_INVENTORY.md](FEATURE_INVENTORY.md). File format decisions come from
[FILE_FORMATS.md](FILE_FORMATS.md). Dependency choices come from
[LANDSCAPE.md](LANDSCAPE.md).

| Milestone | Theme | Main crates | Inventory scope |
|---|---|---|---|
| M0 | Window opens | app, ui, render, core-math | Shell, viewport, navigation |
| M1 | Constrained 2D sketching | sketch, geometry, core-math, io | Sketch P0 |
| M2 | Parametric solids, part 1 | kernel, topology, geometry, model | Extrude, revolve, booleans, timeline, parameters |
| M3 | Parametric solids, part 2, and STEP | kernel, model, io | Fillet, chamfer, shell, sweep, loft, patterns, STEP |
| M4 | Assemblies and joints | model, kernel, ui | Components, joints, motion, BOM |
| M5 | Drawings and v1 hardening | model, render, io, ui, app | Drawings, materials, packaging, scripting |
| M6 | CAM basics | cam, io, render | Setups, 2D/3D milling, simulation, G-code |

M0 through M3 together deliver the P0 core. M4 and M5 complete what most
users need to replace Fusion's Design workspace for mechanical parts. M6
starts the Manufacture workspace.

## Conventions used in every checklist

- "Linux" means a current Ubuntu LTS and Fedora release, on both Wayland and
  X11 sessions, with Mesa (Intel/AMD) and the NVIDIA proprietary driver.
- "All platforms" means Linux plus Windows 10/11 and macOS (Apple Silicon).
- "Round-trips" means: save, close the app, reopen, and the model, its
  timeline and its parameters come back identical, with nothing to recompute
  by hand.
- Every new command must support undo and redo, and must appear in the
  browser tree or timeline where Fusion would show it.
- Reference models used by the checklists live in `tests/models/` (added at
  M1) so every tester uses the same inputs.

---

## M0: Window opens

Goal: a native application window with a 3D viewport, built and shipped from
CI for every platform, that a user can launch and navigate.

**Delivers**: winit window, wgpu renderer, UI shell (toolbar, browser panel,
timeline strip placeholder, status bar), camera controls, empty native
document open/save, CI matrix building Linux, Windows and macOS artifacts.

### Acceptance checklist

- [ ] Download the Linux build from CI (AppImage or tarball), run it, and a
      window titled with the app name and version opens within 3 seconds.
- [ ] The same build runs in a Wayland session and in an X11 session.
- [ ] The Windows and macOS CI artifacts also open a window (smoke-tested
      once per milestone).
- [ ] The viewport shows a ground grid, the origin, the three origin planes
      (XY, XZ, YZ) and the X/Y/Z axes, each toggleable from the browser tree.
- [ ] Orbit, pan and zoom work with the mouse (Fusion default bindings:
      Shift+middle drag orbits, middle drag pans, wheel zooms toward the
      cursor) and the bindings can be switched to another preset.
- [ ] A view-orientation widget (ViewCube equivalent) shows the current
      orientation; clicking a face, edge or corner animates to that view, and
      a Home button returns to the default isometric view.
- [ ] Perspective and orthographic projection can be toggled.
- [x] File, New creates an empty design; File, Save writes a native project
      file; File, Open restores it (the file is empty but valid).
- [ ] Resizing the window, moving it between monitors with different DPI
      scaling, and fullscreen all redraw correctly with crisp text.
- [ ] Light and dark UI themes are available.
- [x] Closing the window with unsaved changes asks to save.
- [ ] Help, About shows version, commit hash, license and the GPU adapter
      in use.
- [ ] The app writes a log file and, on panic, a crash report the user can
      find from Help.

---

## M1: Constrained 2D sketching

Goal: a user can draw a fully constrained 2D profile on any origin plane,
drive it with dimensions, and save it.

**Delivers**: sketch entities and a geometric constraint solver in `sketch`,
2D curve geometry in `geometry`, sketch UI tools, degree-of-freedom feedback,
DXF import/export of sketches in `io`, global undo/redo.

### Acceptance checklist

- [x] Click Create Sketch, pick the XY plane, and the camera turns to look
      straight at the sketch plane.
- [ ] Draw with: line (chained), two-point and center rectangle, center and
      two-point circle, three-point and center-point arc, tangent arc (by
      dragging off a line end), polygon, slot, ellipse, fit-point spline,
      point, and construction lines.
- [ ] While drawing, inferred constraints (horizontal, vertical, coincident,
      tangent, perpendicular) are previewed with glyphs and applied on click.
- [ ] Apply each constraint manually: coincident, collinear, concentric,
      midpoint, fix, parallel, perpendicular, horizontal, vertical, tangent,
      smooth (G2), equal, symmetric. Each shows a glyph that can be selected
      and deleted.
- [ ] Add dimensions (linear, aligned, angular, radial, diameter) by
      clicking geometry. Typing a new value updates the sketch immediately.
- [x] Dimensions accept expressions with units, for example `25 mm + 1 in`
      or `width / 2` after defining a `width` parameter.
- [x] Under-constrained geometry is drawn in one color, fully constrained in
      another, and the status bar shows the remaining degrees of freedom.
      Dragging an under-constrained point moves it while keeping all
      constraints satisfied.
- [x] Adding a conflicting or redundant constraint is refused with a clear
      message naming the conflicting constraints, and the sketch is left
      unchanged.
- [ ] Trim, extend, break, offset, sketch fillet, sketch chamfer, mirror,
      rectangular pattern and circular pattern all work on the
      `tests/models/sketch_bracket` reference sketch.
- [x] Closed regions are detected and shaded as profiles, including nested
      regions (a circle inside a rectangle gives two profiles).
- [x] Undo and redo step through every action, including dimension edits.
- [x] The sketch round-trips through the native file.
- [ ] Insert a DXF file (`tests/models/plate.dxf`) into a sketch, and export a
      sketch to DXF that opens correctly in LibreCAD or QCAD.
- [ ] A sketch with 500 constrained entities stays interactive while
      dragging (no visible stutter on a mid-range laptop).

---

## M2: Parametric solids, part 1

Goal: real parametric 3D modeling. A user turns sketches into solids, edits
any earlier step, and the model recomputes.

**Delivers**: B-rep `topology`, planar/cylindrical/conical/spherical/toroidal
surfaces and NURBS in `geometry`, extrude, revolve and booleans in `kernel`,
the parametric feature tree (timeline), persistent naming of faces and
edges, and the parameter table in `model`. STL export in `io`.

### Acceptance checklist

- [ ] Extrude a sketch profile with each operation: New Body, Join, Cut,
      Intersect, and New Component.
- [ ] Extrude extents: distance, symmetric, two sides, to object (face or
      vertex), and through all; taper angle works.
- [x] Revolve a profile about a sketch line or origin axis, full and partial
      angle.
- [x] Start a sketch on a planar face of a body; project edges into it with
      Project; the projected lines update when the body changes.
- [ ] Construction geometry: offset plane, plane at angle, midplane, plane
      through three points, tangent plane, axis through two points, axis
      through cylinder, point at vertex.
- [x] The timeline at the bottom shows each feature in order. Double-click
      any feature to edit it; the model recomputes and later features follow.
- [x] Drag the timeline marker back to roll back the model, add a feature in
      the middle, and roll forward.
- [x] Reorder, suppress and delete features from the timeline. When a later
      feature can no longer be computed, it is flagged in the timeline with
      an explanation instead of silently disappearing.
- [ ] **Persistent naming test**: on `tests/models/naming_block`, edit the
      first sketch so a face is added before a filleted edge; the later
      features still attach to the same logical edges and faces.
- [ ] Open Change Parameters: create user parameters, use them in sketch
      dimensions and feature distances, change one value and the whole model
      updates.
- [ ] Combine bodies with Join, Cut and Intersect, with and without keeping
      the tool body.
- [x] Measure distance, angle and area between selected entities; Properties
      shows volume, surface area, mass (with a chosen material) and center of
      mass, matching hand calculations on the reference blocks to 6
      significant digits.
- [x] Section analysis: cut the view with a plane and see the solid interior.
- [x] Selection works for faces, edges, vertices, bodies and features, with a
      selection filter and window/crossing selection.
- [x] Export a body to binary and ASCII STL with a chosen refinement; the STL
      opens as watertight in PrusaSlicer or a mesh checker. (File › Export and
      3D Print also write OBJ and 3MF; Insert Mesh brings STL, OBJ and 3MF back
      in as mesh bodies.)
- [ ] A model with 200 timeline features recomputes after an early edit in
      under 2 seconds on a mid-range laptop.

---

## M3: Parametric solids, part 2, and STEP

Goal: the feature set needed for typical machined and printed parts, plus
lossless exchange with other CAD systems through STEP.

**Delivers**: fillet, chamfer, shell, draft, hole, thread, sweep, loft,
patterns, mirror, split, press pull, move/copy in `kernel` and `model`;
STEP AP214/AP242 import and export, 3MF and OBJ export in `io`.

### Acceptance checklist

- [ ] Fillet: constant radius on a chain of tangent edges, variable radius,
      and a corner where three filleted edges meet blends correctly.
- [ ] Chamfer: equal distance, two distances, and distance and angle.
- [ ] Shell a box with one face removed (inside, outside and both sides).
- [ ] Draft faces relative to a pull direction.
- [ ] Hole: simple, counterbore and countersink, placed on a face by points
      in a sketch, with tapped holes recorded as thread data.
- [ ] Thread: cosmetic and modeled threads from the ISO metric and UNC/UNF
      tables.
- [ ] Sweep a profile along a path, with and without a guide rail.
- [ ] Loft between three profiles, with rails and with tangency at the ends.
- [ ] Rib and web from an open sketch line.
- [ ] Rectangular, circular and path patterns of features, faces and bodies;
      mirror of features and bodies about a plane.
- [ ] Split a body with a plane or face; split a face with a sketch.
- [ ] Press Pull offsets a face; Move/Copy translates and rotates bodies.
- [ ] Create primitives directly: box, cylinder, sphere, torus, coil, pipe.
- [ ] Each of these features is editable from the timeline and survives
      edits of earlier features on the `tests/models/m3_suite` models.
- [ ] Import STEP files exported from FreeCAD, Onshape and Fusion 360
      (`tests/models/step/`); bodies, assembly structure, names and colors
      come through, and imported solids can be filleted, cut and extruded.
- [ ] Export a part to STEP AP214 and AP242; the file re-imports into this
      app, FreeCAD and Onshape with identical volume to 6 significant digits
      and no gaps.
      Status: FreeCAD files import, and our AP214/AP242 files re-import into this
      app and FreeCAD with identical volume and area (17 test files); Onshape and
      Fusion 360 are not checked yet, and imported colours and assembly structure
      are flattened in the design.
- [ ] Export 3MF (with units and colors) and OBJ.
- [ ] Physical materials (aluminum, steel, ABS and others) and appearances
      can be assigned per body and per face.
- [ ] Interference check between two overlapping bodies reports the overlap
      volume.
- [ ] Inspect tools: zebra stripes and curvature comb show on a fillet.

---

## M4: Assemblies and joints

Goal: multi-part designs with real mechanical motion, matching Fusion's
component and joint model.

**Delivers**: components and occurrences in `model`, the joint solver in
`kernel` (or a dedicated module), motion UI, rigid groups, contact,
bill of materials, linked external components.

### Acceptance checklist

- [x] Create components, nest them, and see the hierarchy in the browser.
      Activate a component to edit it in context.
- [x] Ground a component; it stays fixed while others move.
- [x] Create each joint type between two components: rigid, revolute,
      slider, cylindrical, pin-slot, planar and ball. Picking joint origins
      snaps to edge centers, face centers and vertices, with flip and offset.
- [x] As-built joint connects two components in their current position.
- [x] Joint limits (min, max, rest) stop motion at the limits.
- [x] Drag a jointed component with the mouse and it moves only along its
      free degrees of freedom; the rest of the mechanism follows.
- [x] Drive Joints sets a joint angle or distance numerically.
- [x] Motion Link couples two joints (gear ratio, rack and pinion).
- [x] Animate a joint and play it back in the viewport (motion study).
- [x] Rigid Group locks several components together.
- [x] Enable contact between two components and they stop instead of
      passing through each other while dragged.
- [x] Insert another native design as a linked component. Edit the source
      design, and the assembly offers to update to the new version.
- [x] `tests/models/four_bar` (a four-bar linkage) and
      `tests/models/gearbox` move correctly when driven.
- [x] Bill of materials lists components, quantities, materials and mass,
      and exports to CSV.
- [x] Export the assembly to STEP with its hierarchy; it imports into
      FreeCAD with the same structure and positions.
- [ ] An assembly of 300 components with 1 million triangles stays at
      30 fps or better while orbiting on a mid-range laptop.
      Status: `cargo run --release -p c360-render --example bench` measures it
      ("300 components": 300 meshes, about 940k triangles, 604 draw calls). On
      the CPU rasterizer of a cloud machine (llvmpipe, 1920×1080, 4x MSAA) it
      takes 274 ms a frame, the same as one 1M-triangle mesh (272 ms), so draw
      calls are not the bottleneck; it still needs a run on laptop GPU hardware.

---

## M5: Drawings and v1 hardening

Goal: everything else a mechanical designer needs to ship a part, plus the
quality bar of a release users can rely on.

**Delivers**: 2D drawings in `model`/`render`, PDF/DXF/SVG export, surface
modeling basics, sheet metal basics, a scripting API, autosave and crash
recovery, installers and packages.

### Acceptance checklist

- [ ] Create a drawing from a design with base, projected, section, detail
      and break views on a sheet with a title block (ISO and ASME templates).
- [ ] Add dimensions (linear, angular, radial, ordinate, baseline), center
      marks, centerlines, text, leaders, balloons, hole and thread notes,
      surface texture symbols, and datum and feature control frames.
- [ ] Insert a parts list linked to the assembly BOM.
- [ ] Change the model; the drawing views and dimensions update, and
      dimensions whose geometry vanished are flagged.
- [ ] Export the drawing to PDF, DXF and SVG; the PDF prints at true scale.
- [ ] Surface basics: extrude, revolve, sweep and loft as surfaces, patch,
      offset, trim, extend, stitch into a solid, and thicken.
- [ ] Sheet metal basics: sheet metal rule (thickness, bend radius, K-factor),
      flange, bend from sketch line, unfold/refold, and flat pattern export
      to DXF.
- [ ] Scripting: a Python or Rhai script in the scripts panel can create a
      sketch, add constraints, extrude it and set parameters; the API is
      documented.
- [ ] Autosave writes recovery data every few minutes; killing the app with
      `kill -9` and restarting offers to recover the unsaved work.
- [ ] Opening a native file written by M2, M3 or M4 builds still works
      (file format versioning and migrations).
- [ ] Packages install and launch: Flatpak, AppImage, `.deb`, `.rpm`, a
      Windows installer and a signed macOS `.dmg`.
- [ ] Units, number formats and keyboard shortcuts are configurable in
      Preferences, and every UI string can be translated.
- [ ] The full M0 to M4 checklists still pass on the release candidate.

---

## M6: CAM basics

Goal: start the Manufacture workspace. A user takes a part designed in the
app to G-code for a 3-axis mill or router.

**Delivers**: the `cam` crate (setups, tool library, toolpath strategies,
material removal simulation, post processing) and a Manufacture workspace
in `ui`.

### Acceptance checklist

- [ ] Switch to the Manufacture workspace and create a setup: pick the WCS
      origin and orientation on the part, define stock as a box with offsets
      or a cylinder, and pick fixture bodies to avoid.
- [ ] Tool library: create flat, ball, bull-nose, chamfer and drill tools
      with holders, feeds and speeds; import and export the library.
- [ ] 2D operations on `tests/models/cam_plate`: face, 2D adaptive clearing,
      2D pocket, 2D contour with tabs and ramp entry, chamfer, and drilling
      (drill, peck, tap cycles) with automatic hole recognition.
- [ ] 3D operations on `tests/models/cam_mold`: 3D adaptive clearing, then
      parallel and scallop finishing, with rest machining from the previous
      operation.
- [ ] Each toolpath previews in the viewport with rapid, lead and cutting
      moves in different colors; editing the model regenerates the toolpath.
- [ ] Simulate shows material removal on the stock, colors gouges and
      collisions with holder or fixtures, and reports machining time.
- [ ] Post-process to G-code with bundled posts for LinuxCNC, GRBL, Fanuc
      and Haas. The LinuxCNC output loads in the LinuxCNC simulator (or
      CAMotics) and cuts the expected shape.
- [ ] Generate a setup sheet (HTML or PDF) listing operations, tools and
      times.
- [ ] Manufacture data (setups, tools, operations) round-trips through the
      native file.

---

## After M6

The inventory marks many features P1 to P3 that fall after M6. The expected
order, to be revisited once M3 ships:

1. Form workspace (T-spline / subdivision modeling) and mesh workspace
   (mesh repair, mesh-to-B-rep).
2. Configurations (table-driven variants), more sheet metal, advanced
   surfacing, multi-axis CAM, turning, additive and laser/waterjet cutting.
3. Rendering (path-traced appearances, decals, turntable) and the Animation
   workspace (exploded storyboards).
4. Simulation (linear static stress and modal analysis first, likely by
   integrating an existing open-source FEA solver).
5. Collaboration and data management on an open, self-hostable backend.

Generative design, cloud-only services and the Electronics workspace are
outside v1 (P3); see the inventory for the reasons.
