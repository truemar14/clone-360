# Fusion 360 feature inventory

A map of what Autodesk Fusion (formerly Fusion 360) does for its users, and
what this project will build to match it. Every row names one user-facing
command or capability, gives it a priority, and assigns the crate that will
own it. Use it to scope milestones ([MILESTONES.md](MILESTONES.md)), to
split work into issues, and to answer "do we plan to support X?".

Research date: 2026-10-19. Each row links the Autodesk documentation it was
taken from (help.autodesk.com unless noted). Fusion changes monthly, so
command names and options drift; when a link and this table disagree, the
link wins and the row should be updated.

## Why this project exists

Autodesk supports Fusion only on Windows, macOS and in a web browser; there is
no Linux build ([system requirements](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/System-requirements-for-Autodesk-Fusion-360.html),
[subscription FAQ](https://www.autodesk.com/solutions/autodesk-fusion-subscription-faq)).
Fusion is also cloud-dependent: offline mode lasts up to two weeks
([offline mode](https://help.autodesk.com/view/fusion360/ENU/?contextId=ASM-FUSION-OFFLINE-MODE)),
and all simulation solves run on Autodesk's servers. This project targets a
native, local-first application that runs on Linux first and on Windows and
macOS too.

## How to read the tables

| Column | Meaning |
|---|---|
| Feature | Fusion's name for the command (default hotkey in parentheses). |
| Description | What it does, with the options that matter for implementation. Where Autodesk sells the feature only in a paid extension, the description says so. |
| Pri | Priority, defined below. |
| Crate | The workspace crate that owns the implementation; a second crate in parentheses does significant supporting work. |
| Ref | Source documentation. |

### Priorities

| Priority | Meaning | Milestones |
|---|---|---|
| **P0** | Core parametric modeling. Without these there is no product: viewport and navigation, constrained sketching, extrude/revolve/sweep/loft, fillet/chamfer/shell/draft, holes and threads, patterns, booleans, construction geometry, parameters and the timeline, mass properties, STEP and STL. | M0 to M3 |
| **P1** | Needed for a credible v1: assemblies and joints, drawings, basic surfacing, basic sheet metal, appearances and surface analyses, scripting, and CAM basics (setups, tools, 2D and core 3D milling, drilling, simulation, posts). | M4 to M6 |
| **P2** | In scope, after v1: Form (T-splines), the full mesh workspace, configurations, advanced CAM (multi-axis, turning, additive, cutting), rendering, animation, local FEA simulation, local versioning. | after M6 |
| **P3** | Out of scope for v1: Autodesk cloud services, generative design, the Electronics workspace, advanced simulation types, PLM. Rows note an open alternative where one is the natural path. | not planned |

### Crates

Crates are named by their directory under `crates/` (the package name is
`c360-<dir>`). Ownership rules: geometry math stays out of UI crates, and every
modeling operation lives in `kernel` so it can be scripted and tested
headless.

| Crate | Owns |
|---|---|
| `core-math` | Vectors, transforms, tolerances, units of measure, numeric solvers. |
| `geometry` | Analytic and NURBS curves and surfaces, intersection, projection, offsets, curvature, subdivision surface math. |
| `topology` | B-rep data structures, Euler operators, validity checks, healing, persistent entity ids. |
| `kernel` | Modeling operations: booleans, extrude, revolve, sweep, loft, fillet, chamfer, shell, draft, split, patterns, primitives, mass properties, tessellation, mesh operations, sheet metal unfold, T-spline operations. |
| `sketch` | 2D/3D sketch entities, the constraint solver, dimensions, sketch tools. |
| `model` | Document model, timeline and recompute, parameters and expressions, components, joints and the assembly solver, configurations, materials, BOM, drawing and animation data. |
| `io` | Every file import and export ([FILE_FORMATS.md](FILE_FORMATS.md)). |
| `render` | wgpu viewport, visual styles, highlighting, analysis displays, section views, hidden-line drawing projection, ray-traced rendering. |
| `ui` | Commands, dialogs, browser tree, timeline widget, view cube, navigation, selection tools, preferences, workspace toolbars. |
| `app` | Entry point, workspace switching, project and document management, versioning, autosave and recovery, scripting host, packaging. |
| `cam` | All of Manufacture: setups, tools, toolpath strategies, stock simulation, post processors, NC programs, setup sheets, additive slicing, nesting. |
| `future: sim`, `future: gen`, `future: ecad` | Workspaces with no crate planned for v1. |
| `n/a` | Autodesk-service features we will not build. |

## Summary

| Area | P0 | P1 | P2 | P3 | Total |
|---|---|---|---|---|---|
| [1. Application shell and navigation](#1-application-shell-and-navigation) | 12 | 7 | 1 | 1 | 21 |
| [2. Design: Sketch](#2-design-sketch) | 64 | 14 | 1 | 0 | 79 |
| [3. Design: Solid modeling](#3-design-solid-modeling) | 67 | 26 | 15 | 4 | 112 |
| [4. Design: Surface modeling](#4-design-surface-modeling) | 0 | 22 | 4 | 0 | 26 |
| [5. Design: Mesh](#5-design-mesh) | 1 | 5 | 18 | 0 | 24 |
| [6. Design: Sheet metal](#6-design-sheet-metal) | 0 | 16 | 3 | 0 | 19 |
| [7. Design: Form (T-splines)](#7-design-form-t-splines) | 0 | 0 | 46 | 0 | 46 |
| [8. Design: Assemblies and joints](#8-design-assemblies-and-joints) | 1 | 28 | 2 | 0 | 31 |
| [9. Design: Parameters, timeline and configurations](#9-design-parameters-timeline-and-configurations) | 13 | 6 | 12 | 0 | 31 |
| [10. Drawings](#10-drawings) | 0 | 56 | 10 | 0 | 66 |
| [11. Manufacture (CAM)](#11-manufacture-cam) | 0 | 40 | 63 | 7 | 110 |
| [12. Simulation](#12-simulation) | 0 | 0 | 18 | 7 | 25 |
| [13. Generative design](#13-generative-design) | 0 | 0 | 0 | 11 | 11 |
| [14. Render](#14-render) | 0 | 2 | 7 | 1 | 10 |
| [15. Animation](#15-animation) | 0 | 0 | 10 | 0 | 10 |
| [16. Electronics](#16-electronics) | 0 | 0 | 0 | 15 | 15 |
| [17. Data management and collaboration](#17-data-management-and-collaboration) | 0 | 0 | 5 | 10 | 15 |
| [18. Platform and extensibility](#18-platform-and-extensibility) | 0 | 2 | 1 | 4 | 7 |
| **Total** | **158** | **224** | **216** | **60** | **658** |

## Contents

The tables are grouped by Fusion workspace and toolbar tab, in the order a user meets them. Sections 1 to 10 cover the Design and Drawing workspaces; sections 11 to 18 cover the other workspaces and the platform. [Research gaps](#research-gaps) lists rows whose sources are weaker.

---

## 1. Application shell and navigation

The window, viewport, browser tree, navigation, selection basics and preferences that every workspace sits inside. The core shell (canvas, browser, ViewCube, navigation, display styles, shortcuts, units and mouse preferences) is M0-M3 work; marking menu, toolbox and multi-viewport come later.

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Data Panel | Project and file browser: projects, folders, versions, open and upload designs; the clone uses local or self-hosted projects instead of Autodesk cloud hubs. | P1 | app (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Application Bar | Top bar with file menu, save, undo/redo, open-document tabs, job status, help and profile. | P0 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Toolbar / workspace switcher | Workspace menu (Design, Generative Design, Render, Animation, Simulation, Manufacture, Drawing) plus tabs (Solid, Surface, Mesh, Sheet Metal, Plastic, Utilities) and their panels. | P0 | ui (app) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Contextual environments | Temporary modes with their own tab and a Finish button: Sketch, Form, Flat Pattern, Unfold, Configure, Edit In Place. | P0 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Browser | Tree of document settings, named views, origin, analysis, joints, components, bodies, sketches and construction geometry; each node has visibility (eye) and activation controls. | P0 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-BASIC-OPERATIONS.htm) |
| Canvas | 3D viewport for selecting, previewing and manipulating geometry. | P0 | render (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| ViewCube | Clickable orientation cube: faces, edges and corners, Home view, set front/top, orthographic or perspective. | P0 | ui (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Navigation Bar | Bottom bar: Orbit, Free Orbit, Constrained Orbit, Look At, Pan, Zoom, Zoom Window, Fit. | P0 | ui (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Display Settings | Visual style (Shaded, Shaded with Visible Edges, Wireframe and others), environment, effects, object visibility, camera, ground plane, full screen. | P0 | render (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Grids and Snaps | Layout grid toggle, grid settings, incremental move, snap to grid. | P1 | ui (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Viewports | Single viewport or multiple synchronized viewports. | P2 | ui (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Marking Menu | Right-click radial menu with eight context commands (Repeat, Delete, Press Pull, Undo and others) plus an overflow list. | P1 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-BASIC-OPERATIONS.htm) |
| Toolbox / shortcuts box (S) | Searchable command box with pinnable shortcuts. | P1 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-BASIC-OPERATIONS.htm) |
| Keyboard shortcuts | Default hotkeys: E Extrude, L Line, C Circle, R Rectangle, D Dimension, Q Press Pull, F Fillet, M Move, J Joint, X Construction, T Trim, H Hole, P Project, I Inspect/Measure, Shift+N component colors, Alt+1/2/3 Form display. | P0 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GUID-F0491540-0324-470A-B651-2238D0EFAC30.htm) |
| Preferences | Mouse pan/zoom/orbit scheme, default up axis (Z-up or Y-up), units, graphics driver and presets, canvas effects, design history default. | P0 | app (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GUID-878489CD-3A23-4303-8450-C2F4F8E410B1.htm) |
| Autodesk Assistant | In-app assistant panel; Autodesk service, out of scope. | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Utilities tab (formerly Tools) | 3D Print, Scripts and Add-Ins, App Store, Manage Materials, Compute All; the clone omits the App Store. | P1 | ui | [doc](https://productdesignonline.com/tips-and-tricks/where-did-the-tools-tab-go-in-fusion-360/) |
| Scripts and Add-Ins | Run, edit and debug API scripts and add-ins (Fusion uses Python/C++); toolbar customizable through the API. | P1 | app | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/UserInterface_UM.htm) |
| Manage Materials | Material library browser and editor. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |
| Compute All (Ctrl+B) | Recompute the whole timeline. | P0 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |
| Delete | Delete selected geometry or features; in parametric mode adds a Delete feature where needed. | P0 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |

Selection modes and filters are in 3.6, Measure in 3.4, Physical Material and Appearance in 3.2, and the Timeline bar in 9.2.

## 2. Design: Sketch

The 2D (and 3D) sketch environment with its create and modify tools, constraints and dimensions, entered from Design > Solid > Create Sketch. Core sketch tools, all standard constraints and dimensions are M0-M3; 3D sketch, text and advanced projection follow in M4-M6.

### 2.1 Sketch environment

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Create Sketch | Start a 2D sketch on a plane or planar face. | P0 | sketch (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-3D-SKETCH.htm) |
| Finish Sketch | Leave the sketch environment. | P0 | ui (sketch) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-3D-SKETCH.htm) |
| Edit Sketch | Re-enter an existing sketch from the browser or timeline. | P0 | sketch (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=SKT-3D-SKETCH) |
| Redefine Sketch Plane | Move a sketch onto a different plane or face. | P1 | sketch (model) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=SKT-3D-SKETCH) |
| Copy / Paste Sketch | Duplicate sketch geometry to another sketch. | P1 | sketch (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=SKT-3D-SKETCH) |
| Save As DXF | Export a sketch to DXF (right-click in the browser). | P0 | io | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=SKT-3D-SKETCH) |
| 3D Sketch toggle | Allow sketch geometry off the sketch plane, moving points with a triad; 3D-capable tools are Line, Arc, Spline, Rectangle, Circle, Ellipse, Point, Text, Conic. | P1 | sketch | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-3D-SKETCH.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-REF-3D-SKETCH-SUPPORTED-CMD.htm) |
| Sketch Palette | Options panel: Construction, Centerline, Look At, Sketch Grid, Snap, Slice, Show Profile, Show Points, Show Dimensions, Show Constraints, Show Projected Geometries, 3D Sketch. | P0 | ui (sketch) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-3D-SKETCH.htm) |
| Construction linetype (X) | Toggle selected curves to construction geometry, which does not form profiles. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-3D-SKETCH.htm) |
| Centerline linetype | Toggle selected lines to centerlines, used as revolve axes and for diameter dimensions. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-3D-SKETCH.htm) |

### 2.2 Sketch > Create

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Line (L) | Line segments; drag from an endpoint to make a tangent arc. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-LINES.htm) |
| Midpoint Line | Line defined from its midpoint outward. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CREATE-LINES.htm) |
| 2-Point Rectangle (R) | Rectangle from two diagonal corners. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-RECTANGLES.htm) |
| 3-Point Rectangle | Rectangle from two points on one edge plus width; can be rotated. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-RECTANGLES.htm) |
| Center Rectangle | Rectangle from a center point and a corner. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-RECTANGLES.htm) |
| Center Diameter Circle (C) | Circle from a center point and a diameter. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-CIRCLES.htm) |
| 2-Point Circle | Circle through two diameter endpoints. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-CIRCLES.htm) |
| 3-Point Circle | Circle through three points. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-CIRCLES.htm) |
| 2-Tangent Circle | Circle of a given radius tangent to two lines. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-CIRCLES.htm) |
| 3-Tangent Circle | Circle tangent to three lines. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-CIRCLES.htm) |
| 3-Point Arc | Arc through a start point, an end point and a point on the arc. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-ARCS.htm) |
| Center Point Arc | Arc from a center, a start point and a sweep. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-ARCS.htm) |
| Tangent Arc | Arc tangent to the end of an existing curve. | P0 | sketch | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SKT-SKETCH-CREATE-ARCS) |
| Circumscribed Polygon | Regular polygon around a circle; set the number of sides. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-POLYGONS.htm) |
| Inscribed Polygon | Regular polygon inside a circle. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-POLYGONS.htm) |
| Edge Polygon | Regular polygon from the length of one edge. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CREATE-POLYGONS.htm) |
| Ellipse | Ellipse from a center, a major axis point and a minor axis point. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-ELLIPSES.htm) |
| Center to Center Slot | Straight slot defined by its arc centers and width. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-SLOTS.htm) |
| Overall Slot | Straight slot defined by its overall length and width. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-SLOTS.htm) |
| Center Point Slot | Straight slot defined from its center point. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-SLOTS.htm) |
| Three Point Arc Slot | Curved slot along a 3-point arc. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-SLOTS.htm) |
| Center Point Arc Slot | Curved slot along a center-point arc. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-SLOTS.htm) |
| Fit Point Spline | Spline through fit points, with tangent and curvature handles. | P0 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CREATE-SPLINES.htm) |
| Control Point Spline | NURBS spline from control vertices; degree 3 or 5. | P0 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CREATE-SPLINES.htm) |
| Insert Fit Point / Insert Control Point | Add points to an existing spline (right-click). | P1 | sketch (geometry) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SKT-SKETCH-CREATE-SPLINES) |
| Show Curvature Comb (spline) | Display curvature on a spline. | P1 | render (geometry) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SKT-SKETCH-CREATE-SPLINES) |
| Conic Curve | Conic section from two endpoints, an apex and a rho value. | P1 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-CONIC-CURVES.htm) |
| Point | Sketch point. | P0 | sketch | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=SKT-SKETCH-CREATE-POINTS) |
| Text | Text in a box with font, height, bold/italic/underline, alignment and spacing; parameters embedded with {}. | P1 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-TEXT.htm) |
| Text On Path | Text that follows a sketch curve. | P1 | sketch | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=SKT-CREATE-TEXT) |
| Mirror (sketch) | Mirror sketch curves about a line, adding a symmetry constraint. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-MIRRORS-PATTERNS.htm) |
| Circular Pattern (sketch) | Pattern sketch curves around a center point. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-MIRRORS-PATTERNS.htm) |
| Rectangular Pattern (sketch) | Pattern sketch curves in one or two directions. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-MIRRORS-PATTERNS.htm) |
| Project (P) | Project edges, faces or bodies onto the sketch plane; optional associative projection link. | P0 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-PROJECT-INCLUDE.htm) |
| Intersect | Create curves where bodies intersect the sketch plane. | P0 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-PROJECT-INCLUDE.htm) |
| Spun Profile | Project the silhouette of a body spun about an axis onto the sketch plane. | P1 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-PROJECT-INCLUDE.htm) |
| Include 3D Geometry | Bring 3D edges and vertices into the sketch without projecting them. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-INCLUDE-3D-GEOMETRY.htm) |
| Project To Surface | Wrap sketch curves onto faces: Closest Point or Along Vector. | P1 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-PROJECT-TO-SURFACE.htm) |
| Intersection Curve | 3D curve where faces or curves intersect. | P1 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-INTERSECTION-CURVE.htm) |
| Isoparametric Curve | Sketch curve along a face's U or V parameter line. | P1 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-CREATE-PROJECT-INCLUDE.htm) |
| Fit Curves To Mesh Section | Fit lines, arcs and splines to a mesh section sketch. | P2 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-CREATE-TOOLS.htm) |
| Sketch Dimension (D) | Context-sensitive dimension (linear, aligned, angular, radial, diameter); driving or driven. | P0 | sketch | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SKT-CREATE-DIMENSIONS) |

### 2.3 Sketch > Modify

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Fillet (sketch) | Round the corner between two curves. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Equal Distance Chamfer (sketch) | Chamfer a sketch corner with equal setbacks. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Distance And Angle Chamfer (sketch) | Chamfer a sketch corner from a distance and an angle. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Two Distance Chamfer (sketch) | Chamfer a sketch corner from two distances. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Trim (T) | Remove a curve segment up to the nearest intersections. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Extend | Extend a curve to the nearest intersecting curve. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Break | Split a curve at its intersections or at a point. | P0 | sketch | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SKT-BREAK) |
| Sketch Scale | Scale sketch entities about a point. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Offset (O) | Offset a chain of curves; Match Topology option. | P0 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Blend Curve | Connect two curve ends with a G1 or G2 continuous spline. | P1 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Move/Copy (sketch) | Translate, rotate or copy sketch entities. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |
| Change Parameters (sketch) | Open the Parameters dialog from inside a sketch. | P0 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-SKETCH-MODIFY-TOOLS.htm) |

### 2.4 Sketch > Constraints

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Horizontal/Vertical | Make a line or two points horizontal or vertical. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Coincident | Place a point on a point or a curve. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Tangent | Make two curves tangent. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Equal | Give two curves equal length or radius. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Parallel | Make two lines parallel. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Perpendicular | Make two lines perpendicular. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Fix/UnFix | Lock or unlock geometry in place. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Midpoint | Place a point at the midpoint of a line or arc. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Concentric | Give arcs and circles a shared center. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Collinear | Place lines on a common infinite line. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Symmetry | Make two entities symmetric about a line. | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| Curvature (G2) | Make curvature continuous between a spline and another curve. | P0 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |
| 3D sketch surface constraints | Coincident-to-surface, line-on-planar-surface, line-parallel-to-surface and line-perpendicular-to-surface constraints that tie 3D sketch points and lines to faces. | P1 | sketch (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/GeometricConstraints.htm) |
| Polygon constraint | Internal constraint that keeps polygon sides equal (API-visible). | P0 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/GeometricConstraints.htm) |
| Auto-constraints / inference | Automatic coincident, horizontal and tangent inference while sketching; suppressed by holding Ctrl. | P0 | sketch (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sketch/files/SKT-CONSTRAINTS.htm) |

## 3. Design: Solid modeling

The Solid tab of the Design workspace: features that create and modify solid bodies, construction geometry, inspection, insert and selection tools. Nearly all of the Create, Modify, Construct and core Inspect rows are M0-M3; plastic tools, advanced analyses and catalog inserts come later or are out of scope.

### 3.0 Concepts the data model must support

- Body types: solid, surface, sheet metal, T-spline (Form) and mesh.
- Feature operations: Join, Cut, Intersect, New Body and New Component (New Component is only available in the Hybrid design type).
- Design history can be captured (parametric timeline) or not captured (Direct Modeling); a Base Feature is an island of direct modeling inside a parametric timeline.
- The Component is the container for bodies, sketches, construction geometry, joints and sub-components; the root (default) component also holds document settings, named views, analyses, joints, contact sets and motion studies.
- Configurations: a Configured Design drives parameters, suppression, visibility, materials, appearances, rules and properties from a table.

### 3.1 Create

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Extrude (E) | Add depth to profiles or faces: Distance, To Object, All; One Side, Two Sides or Symmetric; taper; Join/Cut/Intersect/New Body/New Component. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Revolve | Rotate a profile about an axis: angle, full, to object, symmetric. | P0 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SLD-REVOLVE-SOLID) |
| Sweep | Sweep a profile along a path, optionally with a guide rail or guide surface, twist and taper. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Loft | Blend between profiles with rails or a centerline; end conditions. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Rib | Thin-wall support from an open sketch curve. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Web | Network of thin ribs from intersecting sketch curves. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Emboss | Raise or recess sketch profiles or text onto curved faces: emboss/deboss, wrap. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Boss | Plastic-part screw boss (Plastic tab) with shaft, rib and hole options; needs plastic rules. | P2 | kernel (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Snap Fit | Plastic-part cantilever snap-fit hook and catch. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Rest | Plastic-part rest/standoff pad. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Lip | Plastic-part lip and groove along mating edges. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-FROM-SKETCH.htm) |
| Hole (H) | At Point or From Sketch; Simple/Counterbore/Countersink; tap type Simple, Clearance, Tapped or Taper Tapped; drill point Flat or Angle; extents. | P0 | kernel (model) | [1](https://help.autodesk.com/view/fusion360/ENU/?contextId=SLD-CREATE-HOLE) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-3A76B269-8C8D-437B-8F4A-85D0B2BBA492.htm) |
| Thread | Cosmetic or modeled threads on cylindrical faces, chosen from thread standards. | P0 | kernel (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-HOLE-THREAD.htm) |
| Manage Threads Library | Add custom thread definitions (XML thread data). | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-HOLE-THREAD.htm) |
| Box | Primitive box (creates its own sketch plane). | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-PRIMITIVE.htm) |
| Cylinder | Primitive cylinder. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-PRIMITIVE.htm) |
| Sphere | Primitive sphere. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-PRIMITIVE.htm) |
| Torus | Primitive torus. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-PRIMITIVE.htm) |
| Coil | Helical coil/spring: revolution and height, pitch, spiral; section circular, square or triangular. | P0 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-PRIMITIVE.htm) |
| Pipe | Hollow or solid pipe along a path; circular, square or triangular section. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CREATE-SOLID-PRIMITIVE.htm) |
| Mirror | Mirror bodies, features, faces or components about a plane. | P0 | kernel (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-PATTERNS.htm) |
| Rectangular Pattern | Pattern objects along one or two directions; extent or spacing; suppress instances. | P0 | kernel (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-PATTERNS.htm) |
| Circular Pattern | Pattern objects about an axis. | P0 | kernel (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-PATTERNS.htm) |
| Pattern on Path | Pattern objects along a path curve. | P0 | kernel (model) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SLD-PATTERNS) |
| Geometric Pattern | Pattern features over a face guided by geometry (Plastic tab; may be an extension in some licenses). | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-GEOMETRIC-PATTERN.htm) |
| Create Form | Enter the Form (T-spline) environment; tools listed in section 7. | P2 | ui (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-5E68A3D4-1871-4F15-A80A-B0ACF3B9864A.htm) |
| Create Base Feature | Start a direct-modeling island in a parametric timeline. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_Features.htm) |
| Derive (Insert Derive) | Derive bodies, sketches, parameters or components from another design with an associative link; on both Create and Insert panels. | P1 | model (io) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |
| Generate design alternatives | AI-driven design variants from the Create panel; Autodesk service, out of scope. | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-GENERATE-DESIGN-ALTERNATIVES.htm) |

New Component is listed in 8.1; Thicken and Boundary Fill (also on Solid > Create) are listed in 4.1.

### 3.2 Modify

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Press Pull (Q) | Context-sensitive: offset faces, fillet edges, or extrude profiles. | P0 | kernel (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-02F9ADA3-7556-42A9-8AD1-552728D537AB.htm) |
| Fillet (F) | Round edges: Constant, Chord Length, Variable and Asymmetric radius; G1/G2; corner type Rolling Ball or Setback; tangent chain. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-FILLET.htm) |
| Rule Fillet | Fillet edges by rule (all edges, or between faces/features) with topology options. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-FILLET-SOLID.htm) |
| Full Round Fillet | Fully round a face between two side faces. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-FILLET-SOLID.htm) |
| Chamfer | Equal Distance, Two Distance or Distance And Angle; corner type Chamfer, Miter or Blend. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-CHAMFER.htm) |
| Shell | Hollow a body to a wall thickness; remove faces; inside, outside or both. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Draft | Taper faces from a pull direction: fixed plane, one side, two side, symmetric. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Scale | Uniform or non-uniform scale of bodies, components or sketches. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Combine | Boolean Join, Cut or Intersect of bodies; keep tools; New Component option. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Offset Face | Offset faces by a distance. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Replace Face | Replace faces with a target surface or face. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Split Face | Split faces with a splitting tool (sketch, plane, surface) or isocurve. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Split Body | Split bodies with a plane, surface or sketch; extend the splitting tool. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Silhouette Split | Split a body along its silhouette in a view direction (for molds). | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Move/Copy (M) | Free move, translate, rotate, point-to-point or point-to-position for bodies, components, faces and sketches; create copy. | P0 | model (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-MODIFY-TOOLS.htm) |
| Align | Align one object to another by geometry, with copy and flip options. | P0 | model (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-SOLID-BODY.htm) |
| Delete Face | Delete faces and heal the body (Delete feature). | P0 | kernel (topology) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_Features.htm) |
| Simplify > Remove Features | Detect and remove fillets, holes and small features. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-MODIFY-TOOLS.htm) |
| Simplify > Remove Faces | Remove selected faces and heal. | P1 | kernel (topology) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-MODIFY-TOOLS.htm) |
| Simplify > Replace with Primitives | Replace bodies with bounding boxes or cylinders. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-MODIFY-TOOLS.htm) |
| Physical Material | Assign engineering materials (density and so on) to bodies and components; also in the shell and Edit In Place. | P0 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |
| Appearance (A) | Drag-and-drop render appearances onto bodies, faces and components. | P1 | model (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |

Change Parameters (also on Solid > Modify) is listed in 9.1.

### 3.3 Construct

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Offset Plane | Plane offset from a face or plane. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Plane At Angle | Plane rotated about an edge or line. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-PLANE-AT-ANGLE.htm) |
| Tangent Plane | Plane tangent to a cylindrical or conical face. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TANGENT-PLANE.htm) |
| Midplane | Plane midway between two faces or planes. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Perpendicular Plane | Plane perpendicular to an edge or path. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Plane Through Two Edges | Plane through two coplanar edges or lines. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-PLANE-THROUGH-TWO-EDGES.htm) |
| Plane Through Three Points | Plane through three points. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Plane Tangent To Face At Point | Plane tangent to a face at a point. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-CONSTRUCT-TOOLS.htm) |
| Plane Along Path | Plane normal to a path at a distance along it. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Axis Through Cylinder/Cone/Torus | Axis along a revolved face's axis. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Axis Perpendicular At Point | Axis normal to a face at a point. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Axis Through Two Planes | Axis along the intersection of two planes. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Axis Through Two Points | Axis through two points. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Axis Through Edge | Axis along a linear edge. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Axis Perpendicular To Face At Point | Axis normal to a face at a selected point. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-CONSTRUCT-TOOLS.htm) |
| Point At Vertex | Construction point at a vertex. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Point Through Two Edges | Point at the intersection of two edges or lines. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Point Through Three Planes | Point at the intersection of three planes. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Point At Center Of Circle/Sphere/Torus | Point at the center of a circular edge or revolved face. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Point At Edge And Plane | Point where an edge crosses a plane. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| Point Along Path | Point at a distance along a path. | P0 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |
| User Coordinate System | Construction coordinate system (origin and axes) for placement and joints. | P1 | model (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-CONSTRUCT-TOOLS.htm) |

### 3.4 Inspect

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Measure (I) | Distance, angle, area, position and length between selections; precision and units. | P0 | ui (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-D070A3CB-729F-410F-9DA4-D9DF7F4D55B5.htm) |
| Interference | Detect overlapping volumes between bodies or components; create bodies from the overlaps. | P0 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Curvature Comb Analysis | Curvature combs on edges and curves. | P1 | render (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Zebra Analysis | Stripe reflection to check surface continuity. | P1 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-3F8BA6D3-5DF2-49FA-BE7D-8CCEF718C795.htm) |
| Draft Analysis | Color faces by draft angle relative to a pull direction. | P1 | render (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Curvature Map Analysis | Color map of Gaussian/mean curvature. | P1 | render (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-11FD0802-0100-4131-88D7-37A41F74C6FB.htm) |
| Isocurve Analysis | Show U/V isocurves with curvature combs. | P1 | render (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-ISOCURVE-ANALYSIS.htm) |
| Accessibility Analysis | Check tool/direction accessibility of faces. | P2 | render (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Minimum Radius Analysis | Highlight regions below a minimum radius. | P1 | render (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MINIMUM-RADIUS-ANALYSIS.htm) |
| Environment Map (Reflection) Analysis | Reflection map for surface quality. | P2 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Section Analysis | Live cross-section view through a plane; flip, hatch. | P0 | render (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Center of Mass | Show the center of mass of bodies or components. | P0 | kernel (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Design Advice | Manufacturability and design checks, for example plastic rules. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Fastener Stack Analysis | Analyze fastener stack-ups. | P2 | model (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Display Component Colors (Shift+N) | Color each component distinctly. | P1 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Display Mesh Face Groups (Shift+F) | Show mesh face groups in color. | P2 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |
| Transparent Surfaces toggle | Toggle surface-body transparency. | P1 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-INSPECT-TOOLS.htm) |
| Properties (right-click) | Mass, volume, area, density, bounding box and moments of inertia for a body or component. | P0 | kernel (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSPECT-TOOLS.htm) |

### 3.5 Insert

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Decal | Place an image onto faces with opacity and chain faces. | P2 | render (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |
| Canvas | Place a reference image on a plane. | P1 | model (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |
| Calibrate (Canvas) | Scale a canvas image by a known distance. | P1 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=SLD-INSERT-TOOLS) |
| Insert SVG | Import SVG as sketch geometry. | P1 | io (sketch) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |
| Insert DXF | Import DXF as a single sketch or as one sketch per layer (the sketch DXF import path). | P0 | io (sketch) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |
| Insert Fastener | Insert standard fasteners from a content library; the clone would ship an open parametric fastener library. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |
| Insert McMaster-Carr Component | Browse McMaster-Carr and insert parts as STEP; vendor service, out of scope (users can import vendor STEP files). | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-90FD5419-A8AF-4A7C-AB1E-75D027077709.htm) |
| Insert a manufacturer part | Insert parts from a manufacturer catalog; vendor service, out of scope. | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |
| Insert TraceParts Supplier Components | Insert supplier parts from TraceParts; vendor service, out of scope. | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |

Insert Derive is listed in 3.1, Insert Component in 8.1, Insert Mesh in 5.1.

### 3.6 Select

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Window Selection (1) | Box select; drag direction controls crossing or enclosed selection. | P0 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION-MODES.htm) |
| Freeform Selection (2) | Lasso select. | P0 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION-MODES.htm) |
| Paint Selection (3) | Drag over entities to select them. | P0 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION-MODES.htm) |
| Select By Name | Select entities by name. | P1 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION.htm) |
| Select By Boundary | Select faces inside a boundary. | P1 | ui (topology) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION.htm) |
| Select By Size | Select bodies or components within a size range. | P1 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION.htm) |
| Invert Selection | Invert the current selection. | P1 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION.htm) |
| Select By Seed And Boundary | Select faces flooding from a seed face up to boundary faces. | P1 | ui (topology) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECT-BY-SEED-AND-BOUNDARY.htm) |
| Selection Priority | Prefer Body, Face, Edge or Component on click. | P0 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION.htm) |
| Selection Filters | 23 entity-type filters (bodies, faces, edges, vertices, sketches, profiles, construction, joints, components and more) plus Select Through. | P0 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION-FILTERS.htm) |
| Selection Sets | Save and recall selections as a browser node. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION.htm) |
| Select Other (pick-and-hold) | Choose among overlapping entities under the cursor. | P0 | ui (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SELECTION.htm) |

## 4. Design: Surface modeling

The Surface tab: create, trim and stitch surface bodies and convert between body types. The basic surface set (extrude, revolve, sweep, loft, patch, ruled, offset, trim, untrim, extend, stitch, unstitch, thicken, boundary fill, reverse normal) is M4-M6; merge and T-spline conversions come after v1.

### 4.1 Create

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Extrude (surface) | Extrude open or closed curves into surfaces. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-CREATE-SURFACE-FROM-SKETCH.htm) |
| Patch | Fill a closed boundary with a surface; continuity G0/G1/G2; interior rails. | P1 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-CREATE-SURFACE-FROM-SKETCH.htm) |
| Revolve (surface) | Revolve curves into a surface. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-CREATE-SURFACE-FROM-SKETCH.htm) |
| Sweep (surface) | Sweep curves along a path into a surface. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-CREATE-SURFACE-FROM-SKETCH.htm) |
| Loft (surface) | Loft curves or edges; end conditions G0/G1/G2, Sharp, Point Tangent; rails or centerline; analysis tab. | P1 | kernel (geometry) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SFC-LOFT) |
| Ruled | Ruled surface from edges: Normal, Tangent or Direction. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-RULED.htm) |
| Offset (surface) | Offset faces into a new surface. | P1 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-CREATE-SURFACE-FROM-SKETCH.htm) |
| Thicken | Turn surface bodies into solids with a thickness; also on Solid > Create. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |
| Boundary Fill | Make solid cells from regions enclosed by surfaces, planes and bodies; also on Solid > Create. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |

### 4.2 Modify

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Press Pull (surface) | Offset faces or edges of surface bodies. | P1 | kernel (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Fillet (surface) | Fillet between surface faces or edges. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Chamfer (surface) | Chamfer surface edges. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Trim | Trim surfaces with a cutting tool; pick regions to remove. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Untrim | Remove trimming loops (holes, edges) from a surface. | P1 | kernel (topology) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Extend | Extend surface edges: natural, tangent, perpendicular. | P1 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Stitch | Join surfaces within a tolerance into a quilt or solid. | P1 | topology (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Unstitch | Break a body into separate surface faces. | P1 | topology (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Merge | Merge adjacent faces into one. | P2 | kernel (topology) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Reverse Normal | Flip a surface's normal direction. | P1 | topology | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Scale (surface) | Scale surface bodies. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Split Face (surface) | Split surface faces. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Split Body (surface) | Split surface bodies. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Patch/files/SFC-MODIFY-SURFACE.htm) |
| Delete (surface faces) | Delete faces from surface bodies, leaving openings. | P1 | topology (kernel) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SFC-REF-DELETE) |

### 4.3 Convert

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Convert: T-Splines to BRep | Convert a T-spline body to a BRep body. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=GUID-05F58BC6-C2E8-4965-8CA8-E370CED415A5) |
| Convert: BRep Face to T-Splines | Convert BRep faces to T-splines (direct modeling only). | P2 | kernel (geometry) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=GUID-05F58BC6-C2E8-4965-8CA8-E370CED415A5) |
| Convert: Quad Mesh to T-Splines | Convert a quad mesh to T-splines. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=GUID-05F58BC6-C2E8-4965-8CA8-E370CED415A5) |

## 5. Design: Mesh

The Mesh tab: import, prepare, edit and convert triangle meshes. Mesh import, STL/OBJ/3MF export and basic mesh-to-BRep are needed by v1 (STL export is M0-M3); the full repair, remesh and face-group toolset is after v1.

### 5.1 Create, import and export

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Insert Mesh | Import an STL, OBJ or 3MF file as a mesh body; also on Solid > Insert. | P1 | io (kernel) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-CREATE-TOOLS.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |
| Tessellate | Convert BRep bodies to meshes: High, Medium, Low or Custom refinement; Create Quads. | P1 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=MESH-TESSELLATE) |
| Create Mesh Section Sketch | Create a sketch from a plane cutting through a mesh. | P2 | kernel (sketch) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-CREATE-TOOLS.htm) |
| Export mesh (Save As Mesh) | Export bodies as STL/OBJ/3MF via Utilities > 3D Print or right-click. | P0 | io | [doc](https://productdesignonline.com/tips-and-tricks/where-did-the-tools-tab-go-in-fusion-360/) |

### 5.2 Prepare

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Repair | Repair mesh: Close Holes, Stitch and Remove, One Touch Fix (Wrap), Rebuild. | P2 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=MESH-REPAIR) |
| Generate Face Groups | Segment a mesh into face groups automatically. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-PREPARE-TOOLS.htm) |
| Combine Face Groups | Merge face groups. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-PREPARE-TOOLS.htm) |
| Create Face Group | Create a face group from a manual selection. | P2 | kernel (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-PREPARE-TOOLS.htm) |

### 5.3 Modify

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Direct Edit | Select triangles; delete, extract, flip or smooth them; selection tools Expand To Face Group, Expand To Connected, Grow, Shrink, Invert. | P2 | kernel (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-DIRECT-EDIT.htm) |
| Remesh | Regenerate triangles with uniform or adaptive density. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Reduce | Decimate by tolerance, proportion or face count. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Plane Cut | Cut or split a mesh with a plane; fill the cut. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Shell (mesh) | Hollow a mesh. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Combine (mesh) | Boolean meshes. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Smooth (mesh) | Smooth mesh regions. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Reverse Normal (mesh) | Flip triangle normals. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Erase And Fill (mesh) | Delete faces and fill the hole. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Mesh Align | Align a mesh to geometry. | P2 | kernel (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Texture Extrude | Displace a mesh from a texture image. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Separate | Split a mesh into its disconnected shells. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Move/Copy (mesh) | Transform meshes. | P1 | model (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Scale Mesh | Scale meshes. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |
| Delete (mesh) | Delete mesh bodies. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Mesh/files/MESH-MODIFY-TOOLS.htm) |

### 5.4 Convert

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Convert Mesh | Convert a mesh to BRep: operation Parametric or Base Feature; method Faceted, Prismatic or Organic (Faceted is the basic v1 path, Prismatic and Organic later). | P1 | kernel (topology) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=MESH-CONVERT-TO-SOLID) |

## 6. Design: Sheet metal

The Sheet Metal tab: rule-driven sheet metal components, flanges, bends, unfold and flat patterns. Rules, base/edge/contour flanges, fold, basic hems, unfold/refold and DXF flat patterns are M4-M6; rip, lofted flange and advanced hems come after v1.

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| New Sheet Metal Component | Create a component governed by a sheet metal rule. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-COMPONENTS.htm) |
| Flange: Base Flange | Flat sheet metal body from a closed profile. | P1 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-FLANGES) |
| Flange: Edge Flange | Flange from selected edges at an angle and height; extents Full Edge, Symmetric, Two Sides, Two Offsets; height datum; bend position. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-FLANGES.htm) |
| Flange: Contour Flange | Multi-bend flange following an open profile; can join an existing edge. | P1 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-FLANGES) |
| Flange: Hem | Fold an edge back on itself: Flat, Open, Rolled, Teardrop, Rope or Double (Flat and Open in v1, the rest P2). | P1 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-FLANGES) |
| Flange: Lofted Flange | Transition sheet between two open or two closed profiles. | P2 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-FLANGES) |
| Fold (Bend) | Fold a sheet along straight sketch lines: stationary side, bend angle, flip, bend line position Start/Center/End, bend relief, corner relief, override rules. | P1 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/GUID-D11BA900-A40A-4EC2-85E1-01CBF6BF642C.htm) |
| Convert To Sheet Metal | Apply a sheet metal rule to a uniform-thickness solid (native or imported). | P1 | kernel (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-COMPONENTS.htm) |
| Rip | Rip a sheet metal body along an edge, between points, or across a face so a closed shape can unfold. | P2 | kernel | [doc](https://www.hpacademy.com/previous-webinars/335-sheet-metal-modelling-basics-in-fusion-360/) |
| Unfold | Flatten selected bends from a stationary face to add features across them. | P1 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-UNFOLD) |
| Refold Faces | Return to the folded state and exit unfold mode. | P1 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-UNFOLD) |
| Create Flat Pattern | Full flat pattern with bend lines in its own environment and timeline. | P1 | kernel (model) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-FLAT-PATTERN) |
| Finish Flat Pattern / Exit Flat | Leave the flat pattern environment. | P1 | ui | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-FLAT-PATTERN) |
| Update Flat Pattern | Re-sync the flat pattern after design changes. | P1 | model (kernel) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-FLAT-PATTERN) |
| Export Flat Pattern as DXF | DXF of the flat pattern with layers and a spline-to-polyline option. | P1 | io | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SM-FLAT-PATTERN) |
| Sheet Metal Rules Library | Create, edit, switch, import or export rules; each rule sets name, material, thickness, minimum (miter/rip/seam) gap, bend radius, unfold method/K-factor, bend relief, and 2-bend and 3-bend corner relief. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-RULES-REF.htm) |
| Switch/Edit Sheet Metal Rule (browser) | Change the rule applied to a component from its browser node. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sheet-Metal/files/SM-COMPONENTS.htm) |
| Sheet metal Extrude/Hole/Fillet/Chamfer | Solid tools on the Sheet Metal tab that respect sheet thickness: cuts, holes, corner fillets and chamfers. | P1 | kernel | [doc](https://www.hpacademy.com/previous-webinars/335-sheet-metal-modelling-basics-in-fusion-360/) |
| Corner closure, join by bend, cosmetic bend | Additional sheet metal feature types exposed in the API object model. | P2 | kernel (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_Features.htm) |

## 7. Design: Form (T-splines)

The Form contextual environment (Solid > Create > Create Form) for subdivision/T-spline freeform modeling. The whole environment is after v1 (P2) and depends on T-spline math in geometry and Form ops in kernel.

### 7.1 Create

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Box (form) | T-spline box primitive with face counts and symmetry. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-FORM-PRIMITIVE.htm) |
| Plane (form) | T-spline plane. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-FORM-PRIMITIVE.htm) |
| Cylinder (form) | T-spline cylinder. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-FORM-PRIMITIVE.htm) |
| Sphere (form) | T-spline sphere. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-FORM-PRIMITIVE.htm) |
| Torus (form) | T-spline torus. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-FORM-PRIMITIVE.htm) |
| Quadball | Sphere built from quad patches with no poles. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-FORM-PRIMITIVE.htm) |
| Pipe (form) | T-spline pipe along a path. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-FORM-PRIMITIVE.htm) |
| Face | Draw T-spline faces vertex by vertex (simple or edge mode). | P2 | kernel (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-FORM-PRIMITIVE.htm) |
| Extrude (form) | T-spline from an extruded sketch. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-TSPLINE-FROM-SKETCH.htm) |
| Revolve (form) | T-spline from a revolved sketch. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-TSPLINE-FROM-SKETCH.htm) |
| Sweep (form) | T-spline from a swept sketch. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-TSPLINE-FROM-SKETCH.htm) |
| Loft (form) | T-spline loft between curves. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-CREATE-TSPLINE-FROM-SKETCH.htm) |

### 7.2 Modify

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Edit Form | Move, rotate and scale vertices, edges and faces; transform modes, coordinate spaces, soft modification, loop and ring selection; Alt-drag to extrude. | P2 | kernel (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/GUID-DA558854-D0EE-4C36-AD87-AAA743320DB5.htm) |
| Edit By Curve | Deform a form by editing an associated curve. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Insert Edge | Add edge loops at a position along faces. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Subdivide | Subdivide faces (simple or exact). | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Insert Point | Insert points/edges between existing vertices. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Merge Edge | Merge edges of two bodies or open borders. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Bridge | Connect two sets of faces or edges with new faces. | P2 | kernel | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=FRM-BRIDGE-FACE-EDGE) |
| Fill Hole | Fill openings: reduced star, fill star, collapse. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Erase And Fill (form) | Delete faces and refill smoothly. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Weld Vertices | Merge vertices: vertex-to-vertex, midpoint, tolerance. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| UnWeld Edges | Split edges apart into separate borders. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Crease | Sharpen edges. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| UnCrease | Remove a crease. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Bevel Edge | Add edges either side of an edge to tighten it. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Slide Edge | Slide edges along adjacent faces. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Smooth (form) | Relax/smooth vertex positions. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Cylindrify | Make a region cylindrical about an axis. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Pull | Pull vertices onto a target body or mesh. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Flatten | Flatten vertices onto a plane. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Straighten | Straighten a row of vertices. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Match | Match a T-spline edge to a target curve or edge (G0/G1/G2). | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Interpolate | Fit the control cage so the surface passes through its vertices. | P2 | geometry (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Thicken (form) | Add thickness to a T-spline surface. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Freeze | Lock geometry from editing. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |
| Unfreeze | Unlock frozen geometry. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-MODIFY-TOOLS.htm) |

### 7.3 Symmetry

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Mirror - Internal / Circular - Internal | Symmetry about planes or axes within a body; related commands Clear Symmetry, Mirror - Duplicate and Circular - Duplicate. | P2 | kernel | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-5E68A3D4-1871-4F15-A80A-B0ACF3B9864A.htm) |

### 7.4 Utilities and display

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Display Mode: Box (Alt+1) | Show only the control cage. | P2 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-UTILITIES.htm) |
| Display Mode: Control Frame (Alt+2) | Show the cage and the smooth surface together. | P2 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-UTILITIES.htm) |
| Display Mode: Smooth (Alt+3) | Show the smooth limit surface. | P2 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-UTILITIES.htm) |
| Repair Body | Repair invalid T-spline topology. | P2 | kernel (topology) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-UTILITIES.htm) |
| Make Uniform | Make knot intervals uniform. | P2 | geometry | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-UTILITIES.htm) |
| Convert (form) | Convert between T-spline, BRep and quad mesh. | P2 | kernel (geometry) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-UTILITIES.htm) |
| Enable Better Performance | Faster display of the box mode. | P2 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Sculpt/files/FRM-UTILITIES.htm) |
| Finish Form | Leave the Form environment. | P2 | ui | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/GUID-5E68A3D4-1871-4F15-A80A-B0ACF3B9864A.htm) |

## 8. Design: Assemblies and joints

Components, external references, joints, contact and motion, from the Solid > Assemble panel, the browser and the canvas. Body management is M0-M3; components, every joint type, contact sets, grounding and BOM are M4-M6; motion studies and exploded views follow the Animation workspace. Autodesk overviews: https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-4A0FC166-2FBE-47AE-8F87-52178B05441F.htm (create bodies), https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-E36FD62D-DB42-42E4-AC2F-7CFE8204B723.htm (joints and contact tutorial).

### 8.1 Components and bodies

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| New Component | Create an empty component or convert bodies into a new component (internal or external); also on Solid > Create. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-COMPONENTS.htm) |
| Activate Component | Make a component the active edit target (browser radio button). | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-COMPONENTS.htm) |
| Create Components from Bodies | Turn each selected body into its own component. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-COMPONENTS.htm) |
| Bodies (types and management) | Solid, surface, mesh, T-spline and sheet metal bodies inside components. | P0 | model (topology) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-C1AB4941-D7AD-4D27-A035-2FA9208635B6.htm) |
| Insert into Current Design (external component/xref) | Insert another design as a referenced (external) component; Break Link, Get Latest and Edit In Place apply to it. | P1 | model (app) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-INSERT-TOOLS.htm) |
| Edit In Place | Edit a referenced component in the assembly context, associative or non-associative. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |

### 8.2 Joints

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Joint (J) | Position and connect two components with a motion type; snap modes Simple, Between Two Faces, Two Edge Intersection; offset, angle, flip; motion limits. | P1 | model (ui) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-CREATE-JOINT.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINT-COMMAND.htm) |
| Joint types | Rigid, Revolute, Slider, Cylindrical, Pin-Slot, Planar, Ball. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/GUID-8818AE31-958A-4A59-989B-9875A174C67A.htm) |
| As-Built Joint (Shift+J) | Joint between components in their current positions. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-CREATE-AS-BUILT-JOINT.htm) |
| Joint Origin | Pre-defined joint connection point on a component. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |
| Rigid Group | Lock a set of components together. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |
| Constrain Components | Constraint-based positioning: Align, Tangent (Tangent Constraint replaced Tangent Relationship). | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/CONSTRAIN-COMPONENTS.htm) |
| Drive Joints | Drive a joint to an angle or distance value. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |
| Motion Link | Link the motion of two joints by ratio. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |
| Edit Joint | Edit joint geometry and type. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |
| Edit Joint Limits | Set min, max and rest values per degree of freedom. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |
| Lock / Unlock joint | Freeze a joint's motion. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |
| Suppress / Unsuppress joint | Temporarily disable a joint. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |
| Animate Joint | Preview one joint's motion. | P1 | model (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |
| Animate Model | Animate all joints. | P1 | model (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-JOINTS.htm) |

### 8.3 Contact and motion

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Enable Contact Sets | Turn on collision contact between components. | P1 | model (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-CONTACT-SETS.htm) |
| Enable All Contact | Every component collides. | P1 | model (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-CONTACT-SETS.htm) |
| Disable All Contact | Turn contact off. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-CONTACT-SETS.htm) |
| New Contact Set | Contact between selected components only. | P1 | model (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-CONTACT-SETS.htm) |
| Motion Study | Keyframed joint motion over time with a timeline graph. | P2 | model (ui) | [doc](https://www.autodesk.com/learn/ondemand/tutorial/create-realistic-motion-in-assemblies) |

### 8.4 Positioning, grounding and BOM

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Component Drag | Toggle whether components can be dragged in the canvas. | P1 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |
| Capture Position | Commit dragged positions to the timeline. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |
| Revert Position | Discard uncaptured moves. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |
| Ground / Unground | Fix a component in space or release it. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Assemble/files/ASM-EDIT-IN-PLACE-SUPPORTED-COMMANDS.htm) |
| Bill of Materials (Parts List) | Component list with quantities, shown in drawings as a Parts List table. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-50A3BA0E-8BA4-4F3C-A06C-01E8D7E0B7FF.htm) |
| Exploded views | Created in the Animation workspace and placed in drawings using From Animation. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-CREATE-FROM-DESIGN.htm) |

## 9. Design: Parameters, timeline and configurations

User and model parameters with unit-aware expressions, the parametric timeline, and table-driven configurations. Parameters, expressions and core timeline editing (rollback, edit, reorder, suppress, groups) are M0-M3; direct-modeling mode is M4-M6; configurations are after v1.

### 9.1 Parameters

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Change Parameters | Table of user and model parameters with name, unit, expression, value and comment; also on Solid > Modify. | P0 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-PARAMETERS.htm) |
| User Parameter (add) | Define named values, including text parameters. | P0 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SLD-MODIFY-PARAMETERS) |
| Model Parameters | Auto-named dimensions (d1, d2, ...) grouped by feature. | P0 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-PARAMETERS.htm) |
| Favorites | Star parameters to pin them at the top. | P1 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-PARAMETERS.htm) |
| Expressions | Unit-aware math, functions and if() in any value field. | P0 | model (core-math) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-MODIFY-PARAMETERS.htm) |

### 9.2 Timeline

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Timeline bar | Parametric history bar along the bottom of the window. | P0 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |
| Timeline playback | Go to start, step back, play, step forward, go to end. | P0 | ui (model) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Timeline marker (rollback) | Drag the marker to roll the design back. | P0 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Edit Feature | Re-open a feature's dialog from the timeline. | P0 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Edit Profile Sketch | Open a feature's driving sketch. | P0 | ui (sketch) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Rename (timeline) | Rename a feature. | P1 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Suppress / Unsuppress Features | Skip features in the compute. | P0 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Reorder (drag) | Drag features to change history order. | P0 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Create Group / Ungroup | Collapse features into a group. | P0 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Hide inactive features / timeline settings | Timeline display options. | P1 | ui | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Do not capture design history (Direct Modeling) | Delete the timeline and switch to direct modeling; re-enable capture later. | P1 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Create Selection Set (timeline) | Make a selection set from timeline items. | P1 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Find in Browser / Find in Window | Locate a timeline item's geometry. | P1 | ui | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |
| Timeline error/warning indicators | Red or yellow features that need repair. | P0 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=LP-STEPS-P13N-SNP-GS-OTH-CRD-2) |

### 9.3 Configurations

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Configured Design (Create Configuration) | Turn a design into a configured design that has a table. | P2 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=CFG-OVERVIEW) |
| Configure mode | Environment for editing the configuration table. | P2 | ui (model) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=CFG-OVERVIEW) |
| Configuration Table | Rows are configurations; columns are configured aspects. | P2 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=CFG-OVERVIEW) |
| Theme Tables | Grouped sub-tables, for example size or material. | P2 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=CFG-OVERVIEW) |
| Configuration Rules | Rules that drive cell values. | P2 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=CFG-OVERVIEW) |
| Configure suppression | Suppress features or components per configuration. | P2 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=CFG-SUPPRESSION) |
| Configure feature parameters | Vary feature dimensions per configuration. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Configurations/files/CFG-FEATURE-PARAMETERS.htm) |
| Configure user parameters | Vary user parameters per configuration. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Configurations/files/CFG-USER-PARAMETERS.htm) |
| Configure visibility, material, appearance, rules, properties | Other configurable aspects: visibility, materials, appearances, sheet metal/plastic rules, iProperties. | P2 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=CFG-OVERVIEW) |
| Configured Components (configurable assemblies) | Insert a specific configuration of a design into an assembly and swap it. | P2 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=CFG-OVERVIEW) |
| Configurations in drawings | Drawing views of a chosen configuration; Configuration Table in drawings. | P2 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=CFG-DRAWING) |
| Configurations API | Object model for configurations in the scripting API. | P2 | app (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/Configurations_UM.htm) |

## 10. Drawings

The Drawing workspace: 2D documentation sheets with projected views, dimensions, annotations, tables and PDF/DXF export. Almost all of it is M4-M6 (P1); welding and other exotic symbols, revision clouds, DWG export and animation- or configuration-driven drawings come later. Autodesk overview: https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-5213B984-F606-4A92-993A-C67AB8482F4A.htm (annotation reference).

### 10.1 Creating drawings and setup

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| New Drawing > From Design | Create a drawing from a design: Automatic or Manual; folded or flat pattern. | P1 | model (app) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-CREATE-FROM-DESIGN.htm) |
| New Drawing > From Animation | Drawing using exploded storyboards from the Animation workspace. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-CREATE-FROM-DESIGN.htm) |
| New Drawing Template | Author templates with title blocks, borders and placeholders. | P1 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-TEMPLATES) |
| Title Block / Border editing | Edit or insert title blocks and borders. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-3BF032FB-8A2A-4905-831C-632175ACC2CB.htm) |
| Document Settings (drawing) | Standard (ISO/ASME), units, projection angle (first or third), symbol standards, revision history. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DOCUMENT-SETTINGS.htm) |
| Drawing Preferences | Default standard, sheet sizes and other defaults. | P1 | app (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-PREFERENCES.htm) |
| Sheets (add, rename, reorder) | Multi-sheet drawings from the sheet bar. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |

### 10.2 Views

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Base View | Primary orthographic view: orientation, style, scale, tangent and interference edges, thread edges. | P1 | render (model) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-VIEWS) |
| Projected View | Orthographic or isometric views projected from a parent view. | P1 | render (model) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-CREATE-PROJECTED-VIEW) |
| Section View | Full, Half, Offset or Aligned section with hatch and depth. | P1 | render (kernel) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-SECTION-VIEW) |
| Detail View | Magnified circular or rectangular detail. | P1 | render (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Break View | Shorten long views with break lines. | P1 | render (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-BREAK-VIEW.htm) |
| Drawing View dialog | Edit view style, scale, labels and automated center marks and centerlines. | P1 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-VIEW-DLG.htm) |
| Move (drawing) | Move views or annotations. | P1 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Rotate (drawing) | Rotate views. | P1 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Delete (drawing) | Delete views or annotations. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |

### 10.3 Drawing sketches and geometry

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Create Sketch (drawing) | 2D sketch on a sheet or a view. | P1 | sketch (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-SKETCH-TAB.htm) |
| Drawing sketch tools | Line, rectangle, circle, arc, constraints and dimensions inside drawing sketches. | P1 | sketch | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-SKETCH.htm) |
| Center Line | Centerline between two edges. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Center Mark | Center mark on circles and arcs. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Center Mark Pattern | Center marks for a circular or bolt-circle pattern. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Edge Extension | Extend edges to a virtual intersection. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |

### 10.4 Dimensions

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Dimension (D) | Context-sensitive smart dimension. | P1 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-DIMENSIONS) |
| Ordinate Dimension | Ordinate dimensions from a datum. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Linear Dimension | Horizontal or vertical dimension. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Aligned Dimension | Dimension parallel to geometry. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Angular Dimension | Angle dimension. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Radius Dimension | Radius dimension. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Diameter Dimension | Diameter dimension. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Jogged Radial Dimension | Foreshortened radius for large arcs. | P1 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-DIMENSIONS) |
| Arc Length Dimension | Arc length dimension. | P1 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-DIMENSIONS) |
| Baseline Dimension | Stacked dimensions from a common baseline. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Chain Dimension | Chained end-to-end dimensions. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Auto Dimension | Automatically place dimensions on a view. | P2 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-DIMENSIONS) |
| Dimension Break | Break dimension or extension lines where they cross. | P1 | model (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Arrange Dimensions / Tidy Up | Space and align dimensions. | P1 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-DIMENSIONS) |
| Curve Min/Max | Dimension to arc tangency (minimum or maximum). | P2 | model | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-DIMENSIONS) |
| Flip Arrows / Match Dimension | Dimension editing utilities. | P1 | model (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=DWG-DIMENSIONS) |

### 10.5 Text, symbols and annotations

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Text | Multiline text on the sheet. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Leader | Leader with text. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Note (N) | Smart leader note: hole, thread and bend notes. | P1 | model | [doc](https://www.autodesk.com/products/fusion-360/blog/october-2020-drawings-roadmap-update/) |
| Hole and Thread Note | Callout with hole and thread data. | P1 | model | [doc](https://www.autodesk.com/products/fusion-360/blog/october-2020-drawings-roadmap-update/) |
| Surface Texture | Surface finish symbol. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-A685681D-9D72-441B-88C9-61E821DAABC5.htm) |
| Feature Control Frame | GD&T tolerance frame. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-SYMBOLS.htm) |
| Datum Identifier | GD&T datum symbol. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-SYMBOLS.htm) |
| Welding Symbol | Weld symbols per standard. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-WELDING.htm) |
| Taper and Slope | Taper or slope symbol. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-SYMBOLS.htm) |
| Edge Symbol | Edge condition symbol. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-SYMBOLS.htm) |
| Sketch Symbol | User-defined symbols from sketches. | P2 | model (sketch) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-SYMBOLS.htm) |
| Image (insert) | Place an image on a sheet. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |

### 10.6 Tables and balloons

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Table | General table, edited with the Table dialog. | P1 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-TABLE-DIALOG.htm) |
| Custom Table | User-defined table. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-50A3BA0E-8BA4-4F3C-A06C-01E8D7E0B7FF.htm) |
| Parts List | BOM table linked to balloons. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-50A3BA0E-8BA4-4F3C-A06C-01E8D7E0B7FF.htm) |
| Balloon | Item number balloon. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Renumber | Renumber balloons and parts list. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Align Balloons | Align balloons in rows or columns. | P1 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Bend Table | Sheet metal bend table. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-50A3BA0E-8BA4-4F3C-A06C-01E8D7E0B7FF.htm) |
| Bend Identifier | Tag bends to the bend table. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Hole Table | Table of hole positions and sizes from a datum. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-CREATE-HOLE-TABLE.htm) |
| Configuration Table (drawing) | Table of configuration values. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-50A3BA0E-8BA4-4F3C-A06C-01E8D7E0B7FF.htm) |

### 10.7 Revisions

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Revision History | Revision table. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-50A3BA0E-8BA4-4F3C-A06C-01E8D7E0B7FF.htm) |
| Revision Marker | Revision tag symbol. | P1 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-50A3BA0E-8BA4-4F3C-A06C-01E8D7E0B7FF.htm) |
| Revision Cloud | Cloud outline around a change. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/GUID-50A3BA0E-8BA4-4F3C-A06C-01E8D7E0B7FF.htm) |

### 10.8 Export

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Export PDF | Export sheets to PDF. | P1 | io | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Export DWG | Export to DWG; proprietary format, so DXF export is the open path and DWG needs a library such as LibreDWG. | P2 | io | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Export Sheet as DXF | Export the active sheet to DXF. | P1 | io | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |
| Export CSV | Export tables (parts list) to CSV. | P1 | io | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Drawing/files/DWG-REF-DRAWING-TAB.htm) |

## 11. Manufacture (CAM)

The Manufacture workspace turns design bodies into machine instructions: setups, tool libraries, 2D/3D/multi-axis milling, drilling, turning, probing, additive, cutting and nesting, stock simulation and post processing. CAM basics (setups, tool library, 2D strategies, drilling, core 3D roughing and finishing, simulation without machine, post processing, NC programs, setup sheets) are P1 for milestones M4-M6; multi-axis, turning, probing, additive, cutting and machine simulation follow as P2, and Manufacturing Extension services that depend on Autodesk infrastructure are P3. Fusion's post processors are JavaScript `.cps` files run on Autodesk's proprietary post engine; we will need our own post-processor format and engine (the choice of language/format is not decided here), and we cannot reuse Autodesk's post library directly.

Autodesk overview: https://www.autodesk.com/products/fusion-360/blog/advanced-manufacturing-autodesk-fusion-manufacturing-extension/ , https://www.autodesk.com/products/fusion-360/manufacturing-extension (official Fusion vs Manufacturing Extension capability comparison).

### 11.1 Setups, stock, WCS and libraries

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Setup (milling/cutting) | Defines the operation type (Milling, Turning/Mill-Turn, Cutting, Additive), the model bodies, WCS orientation and origin, fixtures and stock. | P1 | cam | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-CREATE-SETUP) |
| WCS orientation and origin | Axes from model orientation, Z axis/plane + X, Z + Y, X + Y, or an existing coordinate system; origin at model origin, selected point, stock box point or model box point. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-SETUP-MILL.htm) |
| Accessibility analysis | Previews which areas the tool can reach from the chosen WCS orientation. | P2 | cam (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-SETUP-MILL.htm) |
| Fixtures | Any model can be marked as a fixture (vise, clamp, chuck); fixture collisions are highlighted in stock simulation. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-SETUP-MILL.htm) |
| Turning / mill-turn setup | Rotary Z axis, origin (stock/model front/back, chuck front), Safe Z, chuck reference and offset, and Spun Profile that approximates a 2D turning profile. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-SETUP-TURN.htm) |
| Stock definition | Fixed box, relative box (offsets), cylinder and similar stock modes; a bounding solid from Design can also be used as stock. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-USE-BOUNDING-SOLID.htm) |
| Post Process tab and multiple WCS offsets | Program name/number, comment, WCS offset, and repeating a setup at multiple WCS offsets. | P1 | cam | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-CREATE-SETUP) |
| Manufacturing Models | Derived, editable copy of the design used for CAM (arranging, simplifying) without changing the master design. | P2 | cam (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-ARRANGE-AND-ADVANCED-ARRANGE.htm) |
| Tool Library | Central manager for milling, turning, cutting (waterjet/laser/plasma), probe and holder tools, with 3D tool preview. | P1 | cam (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TOOL-LIBRARY-OVERVIEW.htm) |
| Tool library types | Document, Hub, Cloud, Local, Fusion Library (read-only, ANSI etc.) and Vendor libraries; for us document, local and bundled read-only libraries, with hub/cloud libraries out of scope. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TOOL-LIB-TYPES.htm) |
| Cutting data presets (feeds and speeds) | Several presets per tool (material, machine, rough/finish), expression-driven feeds and speeds, copy/paste of presets between tools. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-CREATE-TOOL-PRESET.htm) |
| Tool library import/export | Import `.tools`, `.json`, `.hsmlib`, `.csv`, GTC `.zip`, `.p21`; export `.tools`, `.json`, `.hsmlib`, `.csv`. | P1 | cam (io) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-LIBRARY-EXP-IMP.htm) |
| Template Library | Saves operations as reusable templates (Fusion/Local/Cloud); templates import and export as `*.f3dhsm-template`. | P2 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-TOOLPATH-TEMPLATE-LIBRARY.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TEMPLATE-LIBRARY-SELECTION.htm) |
| Machine Library / machine definitions | Library of CNC machine and additive printer definitions: capabilities, kinematics, post link, multi-axis settings, linked machine model; includes the Machine Builder. | P2 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MACHINES.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MACHINE-DEFINITION.htm) |
| Machine kinematics editor | Kinematics tree of linear and rotary axes (home position, rapid/max feed, TCP, range, resolution), heads, turrets (stations, live tooling) and spindles. | P2 | cam (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MACHINE-EDIT-KINEMATICS.htm) |
| Multi-axis machine settings | Retract-and-reconfigure on overtravel, multi-axis feedrate modes and singularity management. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MACHINES.htm) |
| Tool orientation (3+1 / 3+2 positional) | Overrides the tool axis per operation: Turn/Tilt, Align to View, Surface normal, 4th-axis indexing and 3+2 (moved from extension to base in March 2022). | P2 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TOOL-ORIENTATION-OVERVIEW.htm) [2](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Updates-to-the-Fusion-360-Manufacture-Workspace-and-the-Machining-Extension.html) |
| PMI authoring for CAM | Hole/Thread Notes and Notes used for automated hole machining and inspection. (Fusion: Manufacturing Extension) | P2 | model (cam) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm) |

### 11.2 2D milling

Autodesk renamed some strategies: "2D Adaptive Clearing" is now 2D Adaptive Roughing and "2D Pocket" is now 2D Offset Roughing. Autodesk overview: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-2D-MILLING-OVERVIEW.htm

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| 2D Adaptive Roughing | High-speed roughing with constant engagement (Optimal Load) for open and closed pockets and bosses, with optional slot clearing start. | P1 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDA73542E9-ED9C-4BD9-A87D-3A0ECA8BEB41.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/2D-ADAPTIVE-READ.htm) |
| 2D Offset Roughing (2D Pocket) | Offset pocket roughing with finishing pass, tapered walls and pre-drill entry. | P1 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID67DC60DE-EE42-4BC4-B50D-B28D938D146E.htm) [2](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-2D-POCKET-CMD) |
| Face | Quickly faces the stock top down to Z0. | P1 | cam | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-2D-FACE-CMD) |
| 2D Contour | Profile machining with multiple depths and passes, cutter compensation (in computer/control/wear), tabs, and chamfer mode with a chamfer tool. | P1 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID75B6821B-DE26-4E3B-AF10-4A54131CD9E4.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/2D-CONTOUR-STEPS.htm) |
| Slot | Mills along the centerline of constant-width slots (straight, arc or multi-curve). | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID29D1D526-292A-4322-A305-7D4744BEFEB1.htm) |
| Trace | Follows 3D edges or sketches for single-line engraving or edge cleanup, with chamfer options. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID223F93A7-F88E-4359-B02D-B0C2F11AFA8B.htm) |
| Thread (milling) | Single- or multi-lead thread milling of holes and bosses; thread data manual, automatic (from modeled threads) or from a standard. | P1 | cam | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-2D-THREAD-CMD) |
| Bore | Helical milling of holes and bosses (pitch or ramp angle, finishing and spring passes). | P1 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDAC5A8A1B-4259-4183-9E45-24320E513CAF.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/2D-BORE-STEPS.htm) |
| Circular | Circular milling of straight-walled holes and bosses with ramp on/off; holes picked by face or by diameter range. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID331A9934-78C9-4890-8C71-2372FDBFEDF7.htm) |
| Engrave | V-tool engraving that sharpens corners using the tool tip, controlled by Sharp Corner Angle. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-7111B68D-F0B0-464E-B9A8-09400F4650B9.htm) |
| 2D Chamfer | Chamfering operation; chamfers can also be cut with the chamfer option in 2D Contour or Trace; not editable by toolpath modifications. | P1 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TOOLPATH-MODIFY-OVERVIEW.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID75B6821B-DE26-4E3B-AF10-4A54131CD9E4.htm) |
| 4th-axis Wrap toolpath | Wraps 2D Adaptive, 2D Offset Roughing or 2D Contour around a cylinder for rotary contouring (stayed in base after 2022). | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-7FF25192-AED7-4230-92DC-E22ADF15D498.htm) |

### 11.3 3D milling

Roughing strategies (3D Adaptive Roughing, 3D Offset Roughing) are stock-aware; finishing strategies are not. Autodesk overview: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-3D-MILLING-OVERVIEW.htm

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| 3D Adaptive Roughing (Adaptive Clearing) | Stock-aware high-speed roughing with constant tool load; ramp types predrill, plunge, helix, tapered helix. | P1 | cam | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-3D-ADAPTIVE-CMD) |
| 3D Offset Roughing (Pocket Clearing) | Constant-Z layers cleared with offset passes, helical transitions between layers, optional morphed spiral. | P1 | cam | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-3D-POCKET-CMD) |
| Steep and Shallow | Hybrid finishing: contour passes on steep areas and parallel or scallop passes on shallow areas, split by a threshold angle. (Fusion: Manufacturing Extension) | P2 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-A6933B73-D98F-43AD-BCFD-A450D91C4E61.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/3D-STEEP-AND-SHALLOW-READ.htm) |
| Scallop | Constant-stepover finishing made by offsetting passes inward along the surface. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID77067110-3D88-4DA7-B171-6B27F04CF8B3.htm) |
| Contour (finishing) | Z-level (waterline) profiles at multiple heights for steep areas. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDEA850013-D826-408E-B076-C613834A77F3.htm) |
| Ramp | Like Contour but ramps down the walls so the tool stays engaged. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDB4D404D3-F897-4FF2-A684-3121C3DDB062.htm) |
| Horizontal (Roughing/Finishing) | Detects flat areas and clears them with offset passes, optionally in stages. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDF6889A73-5F67-486B-9E73-9662152D1DAD.htm) |
| Flat | Newer replacement for Horizontal: Offset, Parallel or Profile types, machining over holes, rest machining, 3-axis, polar or 5-axis (inclined) modes. (Fusion: Inclined Flat needs Manufacturing Extension) | P1 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-3D-FLAT-CMD.htm) [2](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Flat-benefits-and-differences-between-Horizontal-and-Flat-milling-in-Fusion-360.html) |
| Parallel | Passes parallel in XY that follow the surface in Z; best for shallow areas. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID17CC1F90-A2A5-4CC3-80EB-B7972E327E0F.htm) |
| Pencil | Traces internal corners and fillets at or below the tool radius (bitangency angle, overthickness, side stepovers). | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDD7ECF22F-BEAA-4B6A-A2CE-DA6F2C08D787.htm) |
| Spiral | Spiral, spiral-with-circles or concentric circles projected onto the surface. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID429D116E-73E2-4046-A8FD-B7A2281B5DA9.htm) |
| Radial | Spoke-like passes projected onto the surface, with inner/outer radius and angle limits. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID6D249502-C436-4060-AC60-910F442AFEEA.htm) |
| Morphed Spiral | Spiral generated from the selected boundary; good for organic surfaces. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID37A40E2E-270D-4BE7-9C72-AA996F9A4B5C.htm) |
| Project | Projects curves onto the surface for engraving on 3D surfaces. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID8F9E90A7-4F77-4461-B8C2-B79F9EED4DE0.htm) |
| Flow | Drives the tool along the U or V direction of selected faces. (Fusion: multi-axis Flow needs Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/3D-FLOW-V2-OVERVIEW.htm) |
| Blend | Passes blended between two curves. (Fusion: multi-axis Blend needs Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm) |
| Geodesic | Finishing on free-form surfaces and undercuts with Blend or Scallop pass types; 3-axis in base. (Fusion: 4/5-axis needs Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-MULTI-AXIS-GEODESIC-READ) |
| Corner | Rest finishing of corners using a reference tool, with steep and shallow pass types. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/3D-CORNER-FINISHING-TASK.htm) |
| Deburr | Finds sharp edges and removes burrs or forms small radii with 3-, 4- or 5-axis motion. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://www.autodesk.com/products/fusion-360/blog/moduleworks-machining-strategies-rotary-pocket-rotary-contour-deburr/) |
| Rest machining | Limits an operation to stock left by earlier operations, bodies or setup stock, with a detection limit and an extension option. | P1 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-3D-FLAT-CMD.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDBE16DCFC-C44E-407B-9B5A-E2D842FF02A8.htm) |
| Common 3D controls | Machining boundaries (none, bounding box, silhouette, selection), tool containment, slope confinement, multiple depths, stock to leave (axial/radial), smoothing, retraction policy, high-feedrate mode. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID37A40E2E-270D-4BE7-9C72-AA996F9A4B5C.htm) |

### 11.4 Multi-axis milling

Base Fusion includes machining with tool orientation (Turn, Tilt, Align to View, Surface normal) and 4th-axis wrap; everything in this table needs the Manufacturing Extension (all 4/5-axis simultaneous machining moved into the extension on 29 March 2022, wrapped toolpaths stayed in base). Autodesk overview: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-MILLING-OVERVIEW.htm , policy history: https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Updates-to-the-Fusion-360-Manufacture-Workspace-and-the-Machining-Extension.html

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| 3+2 Clearing | Automatic 3+2 positional roughing. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm) |
| Swarf | Machines with the side of the tool on chamfers, bevels and tapered walls, driven by surfaces or contour pairs, with synchronization modes. (Fusion: Manufacturing Extension) | P2 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-SWARF.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-6953FDC8-4E7F-46D7-BDD5-28BB0D648755.htm) |
| Advanced Swarf (flank milling) | Full-flute flank milling with upper and lower guide curves and floor tracking; 3, 4 or 5 axis output. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-ADV-SWARF.htm) |
| Multi-Axis Contour | Simultaneous multi-axis contouring along a contour. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-MILLING-OVERVIEW.htm) |
| Multi-Axis Clearing (roughing) | Simultaneous 5-axis roughing. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm) |
| Multi-Axis Finishing | Simultaneous multi-axis finishing. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm) |
| Rotary Pocket (4-axis roughing) | Simultaneous 4-axis roughing with rest machining and ordering by depth or by pocket. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://www.autodesk.com/products/fusion-360/blog/moduleworks-machining-strategies-rotary-pocket-rotary-contour-deburr/) |
| Rotary Contour (4-axis wall finishing) | 4-axis finishing of pocket side walls. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://www.autodesk.com/products/fusion-360/blog/moduleworks-machining-strategies-rotary-pocket-rotary-contour-deburr/) |
| Rotary Parallel | 4-axis rotary parallel finishing. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm) |
| Multi-axis 3D Contour, Flow, Blend and Deburr | Adds multi-axis tool-axis control to existing 3D strategies. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm) |
| 5-axis collision avoidance and tilting | Tilts the tool automatically to avoid tool, holder or fixture collisions, with clearance geometry for 4/5-axis. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-MILLING-OVERVIEW.htm) |

### 11.5 Drilling and hole recognition

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Drill operation | Drilling, counterboring (dwell), chip breaking, deep drilling, guided deep (gun) drilling, tapping (left/right, chip breaking), break-through, reaming, boring, stop/fine/back boring, circular pocket, bore and thread milling, probe and custom cycles; auto-select holes of same diameter. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-DRILL-CMD.htm) |
| Canned drilling cycles | Maps cycles to G81/G82/G73/G83/G84/G74/G85/G86 with their parameters; expands to long-hand moves when the machine lacks a cycle. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-DRILLING-CYCLES.htm) |
| Hole Recognition | Finds hole features, groups them by diameter and assigns actions (spot, drill, counterbore, bore, tap, ream) with tools from chosen libraries, on any plane (3-axis and multi-axis). (Fusion: Manufacturing Extension) | P2 | cam (kernel) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-A4AAF46E-F757-4797-A678-261C201D85F7.htm) [2](https://help.autodesk.com/view/fusion360/ENU/?contextId=EXT-MFG-HOLE-RECOG) |

### 11.6 Turning and mill-turn

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Turning operations (common) | Insert tools and turning modes (OD, ID, face), axial/radial confinement, groove suppression, rest machining, passes and linking. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TURN-OPERATIONS-OVERVIEW.htm) |
| Turning Face | Faces the part end. | P2 | cam | [doc](https://damassets.autodesk.net/content/dam/autodesk/www/pdfs/fusion-manufacturing-extension-comparison-updated-v3.pdf) |
| Turning Profile Roughing | OD/ID roughing with vertical, horizontal or back-cutting cycles, groove suppression, undercut control, even depths, skip wall pass and angled entry. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/TURN-ROUGH-READ.htm) |
| Turning Profile Finishing | OD/ID finishing pass. | P2 | cam | [doc](https://www.autodesk.com/products/fusion-360/blog/turning-capabilities-autodesk-fusion-manufacturing/) |
| Turning Groove (roughing/finishing) | OD/ID/face grooves with side or center entry and depth-first or width-first order. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/TURN-GROOVE-ROUGH-CONC.htm) |
| Turning Thread | OD/ID single-point threading with manual, automatic or standard definitions, infeed modes, canned cycle output and spring pass. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/TURN-THREAD-STEPS.htm) |
| Turning Part (part-off) | Cuts off the finished part. | P2 | cam | [doc](https://www.autodesk.com/products/fusion-360/blog/turning-capabilities-autodesk-fusion-manufacturing/) |
| Turning Chamfer | Chamfers on turned parts. | P2 | cam | [doc](https://damassets.autodesk.net/content/dam/autodesk/www/pdfs/fusion-manufacturing-extension-comparison-updated-v3.pdf) |
| Boring / ID turning | ID profile turning and drilling on the lathe axis. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TURN-OPERATIONS-OVERVIEW.htm) |
| Secondary spindle operations | Secondary Spindle Chuck, Return and part transfer to the sub spindle. | P2 | cam | [doc](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/How-to-perform-a-sub-spindle-transfer-when-turning-in-Fusion-360.html) |
| Mill-turn / turn-mill / live tooling | Milling and turning together in one setup on mill-turn or live-tool lathes. | P2 | cam | [1](https://www.autodesk.com/solutions/mill-turn-software) [2](https://www.autodesk.com/products/fusion-360/blog/advanced-manufacturing-autodesk-fusion-manufacturing-extension/) |

### 11.7 Probing and inspection

Autodesk overview: https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-PROBING-OVERVIEW.htm

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Probe WCS | Uses machine probe cycles to locate stock and features and update the WCS offset; results from a results file or a live connection. (Fusion: live connection needs Manufacturing Extension) | P2 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-PROBE-WCS-OVERVIEW.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-HOW-TO-PROBE-WCS-WORKFLOW.htm) |
| Probe Geometry | Measures holes, bosses, walls and similar features during machining. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-PROBING-OVERVIEW.htm) |
| Inspect Surface | Probe-path inspection of free-form surfaces with in/out-of-tolerance analysis. (Fusion: Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-PROBING-OVERVIEW.htm) |
| Part Alignment / Live Part Alignment | Best-fit alignment from surface inspection that adjusts the WCS on the controller; the live version uses Autodesk's Machine Connector app. (Fusion: Manufacturing Extension) | P3 | cam | [1](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-LIVE-PART-ALIGNMENT-OVERVIEW) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-HOW-TO-LIVE-PART-ALIGNMENT-LIVE-CONNECTION.htm) |
| Manual inspection | Inspection plan (distance, pass/fail, text items with tolerances) for recording caliper or micrometer measurements. | P2 | cam | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-CREATE-MANUAL-INSPECTION) |
| Inspection reports | Saves imported inspection results as a report. (Fusion: partly Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-HOW-TO-PROBE-WCS-WORKFLOW.htm) |

### 11.8 Additive manufacturing

Autodesk overview (per-technology workflows for FFF, SLA/DLP, MJF, SLS, MPBF): https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AM-WORKFLOW-PREPARE-PARTS-FOR-ADDITIVE-MANUFACTURE.htm

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Additive setup | Choose the printer from the Machine Library and print settings; technologies FFF, SLA/DLP, MJF, SLS, MPBF, eBeam, binder jet and DED; FFF/SLA first, metal processes P3. (Fusion: MPBF/eBeam/DED need Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AM-SETUPS.htm) |
| Additive Arrange (2D/3D) | Packs components automatically within the build volume. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TUT-ADDITIVE-FFF-A1.htm) |
| Automatic Orientation | Orientation study that ranks orientations, for example by minimum support area. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TUT-ADDITIVE-SLA-A1-SETUP-ORIENT.htm) |
| Print settings and body presets | Layer height, extrusion width, infill and similar, with per-body presets. | P2 | cam | [doc](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/How-to-start-with-3d-printing-from-Fusion.html) |
| Support structures | FFF: solid volume and solid bar; SLA/metal: volume, bar, polyline; associative and saveable as templates. (Fusion: some types need Manufacturing Extension) | P2 | cam (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AM-WORKFLOW-PREPARE-PARTS-FOR-ADDITIVE-MANUFACTURE.htm) |
| Additive toolpath (slicing) and simulation | Generates the FFF/MPBF toolpath, simulates it and shows print statistics. (Fusion: MPBF needs Manufacturing Extension) | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AM-WORKFLOW-PREPARE-PARTS-FOR-ADDITIVE-MANUFACTURE.htm) |
| Additive output files | FFF G-code via post, 3MF, and machine-specific files (Formlabs `.form`; SLC/PNG/TIFF/SVG for some SLA). | P2 | cam (io) | [doc](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/How-to-start-with-3d-printing-from-Fusion.html) |
| MPBF process (thermal) simulation | Predicts and compensates distortion during metal powder bed printing. (Fusion: Manufacturing Extension) | P3 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-AM-WORKFLOW-PREPARE-PARTS-FOR-ADDITIVE-MANUFACTURE.htm) |
| Multi-axis DED (Feature Construction) | Multi-axis additive deposition toolpaths. (Fusion: Manufacturing Extension) | P3 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-MANUFACTURING.htm) |
| Design > 3D Print command | Sends a body to Manufacture, or exports 3MF, STL (binary/ASCII) or OBJ with mesh refinement settings; can send directly to an external slicer. | P1 | io (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-3D-PRINT.htm) |
| Custom printers | Duplicate and edit generic FFF machines (dimensions, extruders, post). | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MACHINE-DEFINITION.htm) |

### 11.9 Cutting (fabrication) and nesting

Base Fusion has single-sheet nesting, associative updates, cutting toolpaths and workflow automation; multi-sheet nesting, prep tools, material library, reports, comparison, labels, remnant cutting and DXF layer mapping are Manufacturing Extension. Autodesk overview: https://www.autodesk.com/products/fusion-360/blog/advanced-manufacturing-autodesk-fusion-manufacturing-extension/

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Cutting setup (Fabrication tab) | Setup with operation type Cutting. | P2 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-OVERVIEW-FABRICATION-WORKFLOW.htm) |
| 2D Profile (laser/waterjet/plasma/wire EDM) | Sheet cutting with cutting modes (through auto/high/medium/low quality, etch, vaporize), kerf compensation (computer or control), tabs, lead-ins, keep-nozzle-down and pierce settings. | P2 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-C14B9F20-3A39-4930-971E-BDFE268384B9.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-2D-PROFILE-OVERVIEW.htm) [3](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-2D-PROFILE.htm) |
| Arrange (basic) | Arranges components on envelopes (sheets) in Design or Manufacture. | P2 | cam (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-ARRANGE-AND-ADVANCED-ARRANGE.htm) |
| Advanced Arrange | 2D rectangular, 2D true shape and 3D solvers; multiple envelopes; rotations; grain direction; quantities; filler parts; part-in-part; arrange by material. (Fusion: Manufacturing Extension) | P3 | cam | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=NST-AUTOMATED-ARRANGE) |
| Nest Preparation | Classifies components as sheet metal, selected entities, sketches or ignored for nesting. (Fusion: Manufacturing Extension) | P3 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/NST-REF-PREPARE.htm) [2](https://help.autodesk.com/view/fusion360/ENU/?contextId=NST-PREP-ITEMS) |
| Nest studies | Multi-sheet nests by material and thickness, with job quantity, stack size, compute time, desired yield, remnant optimization and associative updates. (Fusion: Manufacturing Extension) | P3 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/NST-REF-STUDY.htm) [2](https://help.autodesk.com/view/fusion360/ENU/?guid=NST-GET-STARTED) |
| Nest compare, reports, labels, DXF export | Compare nests, custom reports, part labels, and DXF export with layer mapping. (Fusion: Manufacturing Extension) | P3 | cam (io) | [1](https://help.autodesk.com/view/fusion360/ENU/?guid=NST-GET-STARTED) [2](https://www.autodesk.com/products/fusion-360/blog/advanced-manufacturing-autodesk-fusion-manufacturing-extension/) |

### 11.10 Toolpath simulation, post processing and NC output

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Simulate (without machine) | Animates the tool and removes stock for milling, turning, cutting, probing and DED; collision detection, GPU fast mode, statistics (volume, machining time) and section view. | P1 | cam (render) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-SIMULATE-OPERATIONS-WITHOUT-MACHINE.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID76F8D8EF-2725-4203-944B-B9345936DDDB.htm) |
| Simulate with Machine | Uses machine definition and post kinematics; checks collisions among machine, stock, fixtures, tool and holder, axis overtravel, retract/reconfigure and rapids into stock. | P2 | cam (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-SIMULATE-OPERATIONS.htm) |
| Stock display and comparison | Stock colorization (comparison against the model shows leftover/gouge with tolerance), material, accuracy, transparency, stop on collision. | P1 | cam (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDB27B568A-3BBF-48A6-B430-BBA619B906D0.htm) |
| Collision timeline and NC code sync | Collision segments on the simulation timeline, and two-way linking between NC code lines and the simulation position. | P2 | cam (ui) | [1](https://www.autodesk.com/products/fusion-360/blog/fusion-machine-simulation-collision-detection/) [2](https://www.autodesk.com/products/fusion-360/blog/machine-simulation-collision-detection-autodesk-fusion/) |
| Toolpath modifications | Trim (polygon, plane or boundary), delete passes or segments, change tool, move start points, edit leads and links, all without recalculating. (Fusion: Manufacturing Extension) | P2 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TOOLPATH-MODIFY-OVERVIEW.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TRIM-TOOLPATH.htm) [3](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-TOOLPATH-MODIFY-DELETE-PASSES.htm) |
| Post processing | Converts operations to NC (G-code) through a post; Fusion posts can be personal (local), installed or cloud (Assets > CAMPosts) and auto-update; we need local posts only. | P1 | cam (io) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-POST-PROCESSING-OVERVIEW.htm) |
| Post Library | Milling, mill-turn, turning, cutting, additive, setup-sheet and intermediate posts (including JSON output); we must ship our own posts for common controllers. | P1 | cam | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-POST-PROCESSOR-LIBRARY-REF.htm) |
| Post processor language and engine | Fusion posts are JavaScript `.cps` configurations run on Autodesk's post engine, documented in the HSM post processor manual; we need our own post-processor format and engine (format undecided). | P1 | cam | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID-0981032D-1BA6-4548-94A3-A53EA0D9D654.htm) [2](https://cam.autodesk.com/posts/reference/configuration.html) |
| NC Programs | Browser objects that group setups and operations, pick machine and post, set post properties, file name expressions and units, run cascading posts and post to the Fusion hub (hub posting out of scope). | P1 | cam (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-REF-NC-PROGRAM.htm) |
| Setup sheets | Setup sheet output: HTML, Excel, CSV, operation sheet and tool sheet. | P1 | cam (io) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-POST-PROCESSOR-LIBRARY-REF.htm) [2](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Invalid-post-processor-configuration-message-when-generating-process-setup-sheet-in-Fusion-Manufacture.html) |

## 12. Simulation

The Simulation workspace sets up and solves FEA studies (loads, constraints, contacts, mesh, results, reports). In Fusion every study solves in Autodesk's cloud (local solve was removed in September 2022) and only linear static stress is in the base subscription; we plan local solving through an external open-source FEA solver, with static stress, modal, thermal and buckling plus the setup and results tooling as P2 after v1, and nonlinear, event, optimization, injection molding and electronics cooling as P3. No crate exists yet, so rows use "future: sim".

Autodesk background: study type list and cloud-only statement https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-8CC26683-A6DD-4FDC-80BD-0DC40D7ACAF2.htm , why local solve was removed https://www.autodesk.com/products/fusion-360/blog/heres-why-were-moving-all-simulation-solves-to-the-cloud/ , support note on local simulation https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/How-to-perform-a-local-simulation-in-Fusion-360.html

### 12.1 Study types

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Static stress | Linear static analysis: displacement, stress, safety factor, reactions; local solve via an external open-source FEA solver. | P2 | future: sim | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SIM-STATIC-STRESS-ANALYSIS) |
| Modal frequencies | Natural frequencies, mode shapes and mass participation, with optional preload. (Fusion: Simulation Extension or tokens) | P2 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) |
| Thermal (steady state) | Steady-state temperature and heat flux under conduction, convection and radiation. (Fusion: Simulation Extension or tokens) | P2 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) |
| Thermal stress | Combined thermal and structural stresses with a stress-free reference temperature. (Fusion: Simulation Extension or tokens) | P2 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) |
| Structural buckling | Linear buckling modes and load multipliers. (Fusion: Simulation Extension or tokens) | P2 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) |
| Nonlinear static stress | Material and geometric nonlinearity with large deformation, solved in steps. (Fusion: Simulation Extension or tokens) | P3 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) |
| Quasi-static event simulation | Large-motion, changing-contact nonlinear static problems. (Fusion: Simulation Extension or tokens) | P3 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) |
| Dynamic event simulation | Explicit dynamics (drop test, impact, snap fit) with element deletion, velocity and acceleration results, Rayleigh damping. (Fusion: Simulation Extension or tokens) | P3 | future: sim | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=PRE-EVENT-SIM) |
| Shape optimization | Topology-style material removal with stress and displacement targets. (Fusion: Simulation Extension or tokens) | P3 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) |
| Injection molding simulation | Fill, visual defects and warpage, with guided results. (Fusion: Simulation Extension or tokens) | P3 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) |
| Electronics cooling | Thermal and airflow simulation of PCB components, heat sinks and fans, with critical temperatures; Tech Preview. (Fusion: Simulation Extension or tokens) | P3 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-8CC26683-A6DD-4FDC-80BD-0DC40D7ACAF2.htm) |

### 12.2 Setup

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Simplify environment | Defeatures and edits the simulation model without changing the design. | P2 | future: sim (kernel) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-SETUP-TAB.htm) |
| Materials | Simulation material assignment, material libraries and property editing. | P2 | future: sim (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-SETUP-TAB.htm) |
| Structural loads | Force, pressure, moment, bearing load, remote force, hydrostatic pressure and remote moment; gravity as a separate setting. | P2 | future: sim | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=SIM-SETUP-STRUCT-LOAD) |
| Structural constraints | Fixed, frictionless, pin, prescribed displacement and remote constraint. | P2 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-STRUCTURAL-CONSTRAINTS-CONCEPT.htm) |
| Contacts | Automatic and manual contacts: bonded, offset bonded, separation (with friction), sliding, rough, free, and self-contact. | P2 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-CONTACT-TYPES-CPT.htm) |
| Mesh settings | Automatic mesh; global size, quality and element order; local mesh controls; each study has its own mesh. | P2 | future: sim (kernel) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-8B876C32-91C7-4E9A-BB30-15F9BD0B229B.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-GENERATE-MESH.htm) |
| Adaptive mesh refinement | Automatic convergence refinement (None, Low, Medium, High, Custom) for static, modal, thermal and thermal stress studies. | P2 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-ADAPTIVE-REFINEMENT-CONCEPT.htm) |
| Study settings | Per-study options: steps, remove rigid body modes, number of modes, frequency range, event duration, damping, result outputs. | P2 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-6C601D7C-4329-4E4C-BFFF-DF4B1089EEA9.htm) |
| Pre-check, DOF view, solve | Model pre-check warnings, degrees-of-freedom view, and solve with job status (Fusion solves in the cloud; we solve locally). | P2 | future: sim | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-B59662BD-5833-43E4-B889-FB51C3A50F6E.htm) |
| Send to Ansys | "Send Study to Ansys Mechanical/Discovery" when Ansys is installed; exporting to an open solver input deck is the natural alternative. | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-SETUP-TAB.htm) |

### 12.3 Results

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Results toolbar | Result tools, deformation scale, mesh/wireframe display, surface probes, min/max. | P2 | future: sim (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/SIM-RESULTS-TAB.htm) |
| Compare | Up to 4 studies side by side with synchronized camera, result and legend. | P2 | future: sim (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-20EDA231-60C1-4282-93E5-BC40485FD8F2.htm) |
| Animate results | Animates results and records them to a file (Fusion also records to the cloud). | P2 | future: sim (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Simulate/files/GUID-8185D3C3-D076-4CA4-8303-9E22E4107E98.htm) |
| Reports | Report generated from a template: cover, properties, study setup and result images. | P2 | future: sim (io) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=SIM-REPORTS-CONCEPT) |

## 13. Generative design

Generative Design synthesizes candidate shapes from preserve/obstacle geometry, loads, objectives and manufacturing methods. In Fusion it is part of the Simulation Extension (formerly the Generative Design Extension) or paid per result with tokens, and studies solve in Autodesk's cloud; the whole workspace is P3 (out of scope for v1, crate "future: gen"), with the Simulation workspace's topology/shape optimization being the natural stepping stone if it is ever attempted.

### 13.1 Study setup and outcomes

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Generative study and settings | Creates a study and controls its synthesis settings. (Fusion: Simulation Extension or tokens) | P3 | future: gen | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=LP-TOOL-LIST-GD) |
| Edit Model environment | Generative model derived from the design: create preserve, obstacle and starting-shape bodies; connector obstacle; remove features; replace with primitives; split face or body. (Fusion: Simulation Extension) | P3 | future: gen | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-MODEL-PREPARATION.htm) |
| Design space | Preserve geometry, obstacle geometry, starting shape, symmetry plane, obstacle offset. (Fusion: Simulation Extension) | P3 | future: gen | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=LP-TOOL-LIST-GD) |
| Design conditions | Structural constraints (fixed, pin, frictionless, remote) and loads applied to preserve geometry only; multiple load cases. (Fusion: Simulation Extension) | P3 | future: gen | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-APPLY-CONSTRAINTS.htm) |
| Objectives and limits | Minimize mass or maximize stiffness, with safety factor, mass target and displacement limits. (Fusion: Simulation Extension) | P3 | future: gen | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-DESIGN-CRITERIA.htm) |
| Manufacturing methods | Unrestricted, additive, milling (2.5-, 3- or 5-axis), 2-axis cutting, casting; several can be compared. (Fusion: Simulation Extension) | P3 | future: gen | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-DESIGN-CRITERIA.htm) [2](https://www.autodesk.com/products/fusion-360/blog/generative-design-introduction/) |
| Study materials | Several candidate materials per study. (Fusion: Simulation Extension) | P3 | future: gen | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=LP-TOOL-LIST-GD) |
| Pre-check and generate | Validates the setup, then generates outcomes in the cloud. (Fusion: Simulation Extension or tokens) | P3 | future: gen | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-WORKSPACE-TOOLBAR.htm) |
| Explore outcomes | Thumbnail, properties, scatter plot and table views; filters; compare up to 4; stress view; design preview; CSV export. (Fusion: Simulation Extension) | P3 | future: gen | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/GD-INV-FUS-TUT-EXPLORE-OUTCOMES.htm) [2](https://help.autodesk.com/view/fusion360/ENU/?guid=LP-TOOL-LIST-GD) |
| Create design from outcome | Produces an editable design (and a mesh design) from an outcome for further work or export. (Fusion: Simulation Extension) | P3 | future: gen | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-GenerativeDesign/files/INV-FUSION_TUT.htm) |
| Fluid Path study | New study type available through the Insider program. (Fusion: Simulation Extension, Insider) | P3 | future: gen | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIMULATION.htm) |

## 14. Render

The Render workspace produces photoreal images from appearances, scene settings and HDRI environments, using in-canvas and offline ray tracing. Appearances and texture mapping are P1 (needed for a credible v1 viewport); the rest of the workspace (scene, decals, local ray-traced render, gallery, turntable) is P2 after v1, and Autodesk cloud rendering is P3.

Autodesk overview (end-to-end render tutorial): https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/GUID-834C5728-53CA-41BA-AF07-2DC992A568AD.htm

### 14.1 Appearances and scene

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Appearances | Visual-only materials applied to bodies, components or faces, separate from physical materials; library plus custom "My Appearances". | P1 | model (render) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/RND-MATS-APPEARANCES.htm) [2](https://www.autodesk.com/products/fusion-360/blog/understanding-the-render-workspace-in-fusion-360/) |
| Texture map controls | Orients and positions textures on bodies. | P1 | render (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/RND-MATS-APPEARANCES.htm) |
| Scene settings | Environment brightness and position; background (environment or solid color); ground plane, flatten ground, reflections and roughness; perspective or orthographic camera, focal length, exposure, depth of field, aspect ratio. | P2 | render (ui) | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=RND-SCENE-SETTINGS) |
| Environment library and custom HDRI | Built-in HDRI lighting styles; custom environments as EXR, HDR, PIC, RGBE or XYZE. | P2 | render (io) | [1](https://help.autodesk.com/view/fusion360/ENU/?contextId=RND-SCENE-SETTINGS) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/GUID-0A159555-E362-4150-AE4F-E9E1308FEF40.htm) |
| Decals | Image placed on faces with position, size and opacity, optionally chained across faces. | P2 | render (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/RND-MATS-APPEARANCES.htm) |

### 14.2 Rendering and output

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| In-canvas render (ray tracing) | Real-time progressive ray tracing with global illumination in the viewport, Fast and Advanced quality, and image capture. | P2 | render | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/GUID-24DC51D8-DC8C-4CE6-9574-B3CDE4EA2458.htm) |
| Render (local) | Offline background render on the local machine with presets (web, mobile, print, video, custom) and quality levels. | P2 | render (app) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/GUID-24DC51D8-DC8C-4CE6-9574-B3CDE4EA2458.htm) [2](https://help.autodesk.com/cloudhelp/JPN/Fusion-Render/files/GUID-AFA42779-F9EB-4586-9DC2-A658646C0294.htm) |
| Render (cloud) | Autodesk cloud render; standard quality under 1 MP free, larger or Final quality costs tokens; not on Personal. (Fusion: tokens) | P3 | n/a | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Render/files/GUID-24DC51D8-DC8C-4CE6-9574-B3CDE4EA2458.htm) [2](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Fusion-360-Free-License-Changes.html) |
| Rendering Gallery | Stores renders; re-render, adjust exposure, download (with transparent background), render as turntable. | P2 | render (app) | [doc](https://www.autodesk.com/products/fusion-360/blog/understanding-the-render-workspace-in-fusion-360/) |
| Turntable | Turntable animation rendered from a gallery item. (Fusion: cloud turntable uses tokens) | P2 | render | [doc](https://www.autodesk.com/products/fusion-360/blog/understanding-the-render-workspace-in-fusion-360/) |

## 15. Animation

The Animation workspace builds storyboards of component moves, explodes, visibility and camera actions for assembly instructions and videos. It is P2 (after v1), built on the components and joints from M4-M6; storyboard data lives in model, playback and video frames in render.

### 15.1 Storyboards and actions

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Storyboards and timeline | Each storyboard is one animation made of actions on a timeline; a scratch zone holds non-recorded setup moves. | P2 | model (ui) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-25E6D2E0-8057-4BFF-93B3-E7AEE2C4404A.htm) |
| Action types | View changes, component move/rotate, visibility toggles, callouts; editable durations and start/end times. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-25E6D2E0-8057-4BFF-93B3-E7AEE2C4404A.htm) |
| Transform Components | Moves or rotates components with a manipulator, recorded as actions. | P2 | ui (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-4BEC0989-5316-44BE-8BB2-1A8F00626F4A.htm) |
| Restore Home | Animates a component back to its Design position. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/ANI-TRANSFORM.htm) |
| Auto Explode (one level / all levels) and Manual Explode | Automatic and manual exploded views, optionally sequential. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/ANI-TRANSFORM.htm) |
| Show/Hide (with fade) and Appearance override | Visibility actions with fades, plus appearance changes. | P2 | model (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/ANI-TRANSFORM.htm) |
| Views (camera) and trail lines | Camera view actions, and trail lines on exploded parts. | P2 | render (model) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-B1D01B42-5A3F-452C-B375-1019E5D19547.htm) |
| Annotations / Callouts | Callout pins with notes on the assembly. | P2 | model (render) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Configurations/files/CFG-ANIMATE.htm) |

### 15.2 Output

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Publish Video | Exports the current or all storyboards as video at preset sizes (Fusion: AVI on Windows, MP4 on Mac; we need one cross-platform format); Fusion also shares via the web client. | P2 | render (io) | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-A3204116-91D7-4F57-B6DA-3CDF3C70C54E.htm) |
| Drawing from animation | New Drawing > From Animation creates exploded-view drawings, including for configurations. | P2 | model | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Configurations/files/CFG-ANIMATE.htm) |

## 16. Electronics

The Electronics workspace is Autodesk's EAGLE-derived ECAD (schematic, PCB layout, libraries, autorouting, manufacturing outputs, SPICE and 3D PCB sync). The whole workspace is P3 and out of scope for v1 (crate "future: ecad"); the natural open path is KiCad integration instead, for example importing KiCad boards as 3D PCB bodies via STEP/IDF and keeping ECAD work in KiCad.

### 16.1 Design and editors

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Electronics design workflow | Electronics Design document linking schematic, 2D PCB and 3D PCB, plus a library document (Personal: 2 schematic sheets, 2 layers, 80 cm² board); KiCad integration instead. | P3 | future: ecad | [1](https://help.autodesk.com/view/fusion360/ENU/?contextId=ECD-PROJECTS) [2](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Fusion-360-Free-License-Changes.html) |
| General capabilities | 150×150 in drawing area, up to 255 layers (64-layer support also cited), script files, C-like User Language (ULP), XML data format, design blocks, assembly variants, PDF and image export, BOM. | P3 | future: ecad | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-FEATURES.htm) |
| Schematic editor | Hierarchical schematics (modules and ports, any depth), up to 999 sheets, net cross-references, bus/pin breakout, forward/back annotation, automatic board generation, no-connect flags; KiCad Eeschema is the open alternative. | P3 | future: ecad | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-FEATURES.htm) [2](https://forums.autodesk.com/t5/fusion-electronics-forum/what-s-new-in-fusion-electronics-march-2025/td-p/13405218) |
| Electrical Rule Check (ERC) | Schematic error check and schematic-to-layout consistency check. | P3 | future: ecad | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-FEATURES.htm) |
| 2D PCB layout editor | SMD, blind/buried vias, any-angle rotation, push/shove and obstacle-avoid routing, QuickRoute, guided routing, differential pairs, meanders/QuickTune, fanout, copper pours, layer stack manager, net classes; KiCad Pcbnew is the open alternative. | P3 | future: ecad | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-FEATURES.htm) [2](https://assets.library.io/migrationGuides/migration-guide-EAGLE.pdf) |
| Autorouter | Integrated ripup-and-retry autorouter, TopRouter (gridless), BGA escape router, multi-core, up to 16 signal layers. | P3 | future: ecad | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-FEATURES.htm) |
| Design Rule Check (DRC) / Live DRC | Rule sets (`.dru`/EDRU) with priorities and custom rule scopes, and live DRC in an errors panel. | P3 | future: ecad | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-DESIGN-RULES.htm) [2](https://www.autodesk.com/products/fusion-360/blog/autodesk-fusion-electronics-pcb-design-constraints-re-imagined/) |

### 16.2 Libraries and 3D

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Libraries / Library Manager | Managed shared libraries with components (symbol, footprint, 3D package), import from EAGLE and library.io. | P3 | future: ecad | [1](https://www.autodesk.com/products/eagle/features) [2](https://assets.library.io/migrationGuides/migration-guide-EAGLE.pdf) |
| Footprint editor | SMD/PTH pads and pad arrays, any pad shape, NPTH holes, DXF/SVG insert, IPC calculators. | P3 | future: ecad | [1](https://assets.library.io/migrationGuides/migration-guide-EAGLE.pdf) [2](https://www.autodesk.com/products/fusion-360/blog/18-things-need-to-know-fusion-360-electronics/) |
| 3D Package Generator | Templates that build 3D component models, or packages modeled by hand in the Design workspace. | P3 | future: ecad | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-FEATURES.htm) [2](https://assets.library.io/migrationGuides/migration-guide-EAGLE.pdf) |
| 3D PCB / ECAD-MCAD sync | Push to 3D PCB, create 3D PCB from a sketch, link and sync state between 2D and 3D, outline driven from either side, interference checks against the enclosure; KiCad board import via STEP/IDF is the open path. | P3 | future: ecad (io) | [1](https://www.autodesk.com/products/fusion-360/blog/3d-pcb-fusion-360-tutorial/) [2](https://help.autodesk.com/view/fusion360/ENU/?contextId=ECD-PROJECTS) |

### 16.3 Outputs and analysis

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| CAM Processor / manufacturing outputs | Gerber RS-274X and X2, Excellon drill, ODB++, pick-and-place, BOM, netlists, PDF; CAM jobs (`.cam`, `.gbrjob`), CAM Preview, one-click export. | P3 | future: ecad | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-PREP-MFG-DATA.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-CAM-PROCESSOR-DO.htm) [3](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-EXPORT-ODB.htm) [4](https://www.autodesk.com/products/fusion-360/blog/how-to-export-gerber-and-odb-manufacturing-files-in-autodesk-fusion/) |
| SPICE simulation (ngspice) | Bundled ngspice: operating point, DC sweep, AC sweep, transient; digital and mixed-signal; ngspice libraries; SPICE model mapping; voltage and phase probes. | P3 | future: ecad | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECAD-SIM-SPICE-CPT.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-SIMULATE-PREREQS-TSK.htm) [3](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-SPICE-MODELS-CPT.htm) |
| Signal integrity | Impedance, propagation delay and coupling analysis with a color-coded overlay; no longer sold (a third-party source says discontinued 27 March 2026). (Fusion: Signal Integrity Extension, retired) | P3 | future: ecad | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Extensions/files/EXT-SIGNAL-INTEGRITY.htm) [2](https://pcbsync.com/fusion-360-electronics-pcb/) |
| Electronics cooling (cross-reference) | PCB thermal and airflow study in the Simulation workspace; see 12.1. (Fusion: Simulation Extension) | P3 | future: sim | [doc](https://www.autodesk.com/products/fusion-360/features) |

## 17. Data management and collaboration

Fusion's data management is built on Autodesk cloud hubs: projects, versions, references, sharing, the web client and Fusion Manage PLM. Our clone is local-first, so local versioning/milestones, design references, a project browser, search and offline-first storage are P2 (after v1, owned by app), while hub, sharing, web client, PLM and mobile services are P3 with no crate (n/a).

### 17.1 Projects, versions and references

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Data Panel | Browses hubs, projects, folders and designs with search, sorting/filtering, "used in"/"uses", related drawings and version history; for us a local project browser. | P2 | app (ui) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) [2](https://www.autodesk.com/products/fusion-360/blog/fusion-data-panel-guide/) |
| Hubs, projects, roles, folders | Hub contains projects (open, closed or secret), folder-level permissions, roles Viewer/Reader/Editor/Manager/Folder Admin, groups; local projects and folders cover our need. | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Import/files/GUID-D28CA076-F78E-41FC-8F97-98F311B1D01C.htm) |
| Design references (distributed designs) | External component references with out-of-date notification and update; rename or move without breaking links. | P2 | app (model) | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=ASM-DESIGNS) |
| Versioning, milestones, collaborative editing | Every save is a version and milestones mark important versions; collaborative-editing hubs use changes plus versions with a History panel. Local versioning and milestones are P2; real-time collaborative editing is P3. | P2 | app | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=TPD-DESIGN-MILESTONES) |
| Search | Search in Home, Data Panel and the web client, including properties, part numbers and referenced contents; for us local project search. | P2 | app | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Import/files/FSN-HUB-SEARCH.htm) |
| Offline mode and cache | Manually cache designs, folders or projects; work offline up to 2 weeks; queued saves with last-save-wins. Our local-first storage makes offline the default. | P2 | app | [doc](https://help.autodesk.com/view/fusion360/ENU/?contextId=ASM-FUSION-OFFLINE-MODE) |

### 17.2 Sharing and collaboration services

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Share public link | File > Share > Share Public Link, optionally downloadable; hub admins enable or disable sharing; Personal links are view-only. | P3 | n/a | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Import/files/FT-ENABLE-FILE-SHARE-HUB.htm) [2](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/How-to-share-a-link-to-a-design-with-project-collaborators-in-Fusion-360.html) |
| Fusion web client (formerly Fusion Team) | Browser companion: projects, members, viewing 50+ 2D/3D formats, section, explode, measure, markups, comments, activity feed, BOM/properties tabs, export from the web. | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/FT-WEB-CLIENT.htm) |
| Comments and markups / design review | Comment and mark up 2D/3D designs in the browser, individually or as a group; markups on public links are local only. | P3 | n/a | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/FT-WEB-CLIENT.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-Import/files/GUID-D28CA076-F78E-41FC-8F97-98F311B1D01C.htm) |
| Hub administration | Admin pages: members and roles, hub settings (file sharing and similar), item numbering schemes. | P3 | n/a | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Import/files/FT-ENABLE-FILE-SHARE-HUB.htm) [2](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/Projects-Missing-from-Fusion-360.html) |
| Mobile app | View, mark up and comment on iOS and Android; no modeling. | P3 | n/a | [doc](https://www.autodesk.com/solutions/autodesk-fusion-subscription-faq) |

### 17.3 Fusion Manage (PLM)

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Fusion Manage: item numbers | Automatic unique item numbers using configurable numbering schemes. (Fusion: Manage) | P3 | n/a | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Manage/files/MNG-ITEM-NUMBERS.htm) [2](https://www.autodesk.com/products/fusion-360/blog/introducing-configurable-numbering-schemes/) |
| Fusion Manage: lifecycle and release | Lifecycle states (Unreleased > Pre-Production > Production), revisions, Quick Release. (Fusion: Manage) | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-Manage/files/MNG-INTERFACE.htm) |
| Fusion Manage: change orders and workflows | Change orders with reviewers and approvers, change requests, problem reports, change tasks, approval templates, dashboard, outstanding work. (Fusion: Manage) | P3 | n/a | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-Manage/files/MNG-INTERFACE.htm) [2](https://www.autodesk.com/support/technical/article/caas/tsarticles/ts/7L3JPPhTEiUVvJ9JMTPZYw.html) |
| Fusion Manage: full PLM | Cloud PLM: BOM management, change and release, tasks, portfolio, requirements, open API for ERP/CRM, mobile. (Fusion: Manage, separate product) | P3 | n/a | [doc](https://www.autodesk.com/products/fusion-360/fusion-manage) |

## 18. Platform and extensibility

Fusion's platform layer is its Python/C++ (and preview TypeScript) API for scripts and add-ins, the CAM API, ECAD scripting and Autodesk-hosted services (App Store, cloud Automation API, AI assistant). Our scripting API for scripts and add-ins is P1 (milestones M4-M6, owned by app), the CAM API follows CAM as P2, and Autodesk services are P3. The post processor engine is covered in 11.10.

Notes: Fusion's Design Extension (Configuration Rules, Plastic Rules and tools such as boss, snap fit, rib/web draft, presets, Geometric Pattern, organic mesh conversion, Volumetric Lattice, Design Advice) is covered by the Design workspace sections of this inventory, see https://help.autodesk.com/view/fusion360/ENU/?contextId=EXT-PRODUCT-DESIGN , https://www.autodesk.com/products/fusion-360/blog/advanced-design-autodesk-fusion-design-extension/ , https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-SNAP-FIT.htm . Fusion's extension purchase model (in-app Purchase Manager, 7-day trial, daily access for Flex tokens or monthly/yearly) has no equivalent in an open-source clone, see https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/What-features-are-available-when-adding-the-manufacturing-extensions-to-Fusion-360.html , https://www.autodesk.com/solutions/autodesk-fusion-subscription-faq .

### 18.1 APIs and scripting

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Fusion API: scripts and add-ins | One API from Python and C++ (TypeScript in preview); scripts run once, add-ins load at startup, add commands and UI and handle events; managed in the Scripts and Add-Ins dialog with per-OS default folders. | P1 | app (ui) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/WritingDebugging_UM.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/PythonSpecific_UM.htm) [3](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CPPSpecific_UM.htm) [4](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/PythonTemplate_UM.htm) |
| Custom events and threads | Worker threads communicate back to the main thread through custom events. | P1 | app | [doc](https://help.autodesk.com/view/fusion360/ENU/?guid=GUID-F9FD4A6D-C59F-4176-9003-CE04F7558CCC) |
| CAM API | `adsk.cam`: setups and operations, async toolpath generation, NC programs and post processing, setup sheets, templates, machining time, hole/pocket recognition, additive FFF automation. | P2 | app (cam) | [1](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CAMIntroduction_UM.htm) [2](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CAM.htm) [3](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/cam_NCProgram.htm) [4](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/CAMManager.htm) [5](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/HoleAndPocketRecognition_Sample.htm) |
| ECAD scripting | EAGLE-style script files and the ULP C-like User Language in Electronics; KiCad's own scripting instead. | P3 | future: ecad | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-ECAD/files/ECD-FEATURES.htm) |

### 18.2 Autodesk services

| Feature | Description | Pri | Crate | Ref |
|---|---|---|---|---|
| Autodesk App Store for Fusion | Store for community and commercial add-ins (Windows/Mac installers); a community add-in index would be the open alternative. | P3 | n/a | [1](https://apps.autodesk.com/FUSION/en-us/Home/Index) [2](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/How-to-install-an-ADD-IN-and-Script-in-Fusion-360.html) |
| Fusion Automation API (APS Design Automation) | Runs Fusion API scripts headless in the cloud (TypeScript) against hub data to read/modify designs and generate CAM; GA since May 2025, 3.0 Flex tokens per processing hour; a local headless batch mode would be the open alternative. (Fusion: tokens) | P3 | n/a | [1](https://aps.autodesk.com/automation-apis) [2](https://aps.autodesk.com/blog/design-automation-api-fusion-now-generally-available) [3](https://aps.autodesk.com/blog/get-started-automation-api-fusion) [4](https://aps.autodesk.com/en/docs/design-automation/v3) |
| Autodesk Assistant | In-app AI assistant panel. | P3 | n/a | [doc](https://help.autodesk.com/cloudhelp/ENU/Fusion-GetStarted/files/GS-THE-FUSION-INTERFACE.htm) |

## Research gaps

Where the sources behind a row are weaker than a dedicated Autodesk help page:

- Sheet metal Rip has no dedicated Autodesk help page in this research. It is confirmed as a toolbar command by the HPA webinar transcript and the AU handout. Fold (labelled "also known as Bend") does have a help page.
- Motion Study, Ground/Unground, Bill of Materials and exploded views have no dedicated help page here. They link to related pages (a tutorial, the Edit In Place list, drawing tables, and create-from-animation).
- Form symmetry commands (Mirror - Internal, Circular - Internal, Clear Symmetry and the Duplicate variants) are referenced through the Create Form page. No dedicated symmetry page was found.
- These URLs returned not found and are not cited: SKT-SKETCH-CREATE-TOOLS.htm and SKT-REF-SKETCH-PALETTE.htm.
- The Plastic tab commands (Boss, Snap Fit, Rest, Lip, Geometric Pattern) need the plastic rules feature, which may be an extension in some licenses.
- Some Design rows (Move/Copy, Simplify, some Construct tools) cite Generative Design help pages, which document the same commands.
- A few rows cite non-Autodesk pages (a webinar, a migration guide, community sites) because no Autodesk page documents that command; their Ref links point outside autodesk.com: Utilities tab, sheet metal Rip and related sheet metal tools, Motion Study, and a few Electronics rows.
- help.autodesk.com blocks direct automated fetching, so pages were read through a search and fetch service; spot-check a link before relying on a detail.
