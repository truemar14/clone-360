# c360-model

The parametric document: component tree, parameters, the feature timeline, undo/redo
and (in progress) regeneration and the native format. It knows nothing about B-rep data
structures; it talks to a kernel and a sketch solver only through traits it defines.

## Pieces

| Module | What it holds |
|---|---|
| `ids` | Typed ids. `BodyId` is *(creating feature, ordinal)*, so regeneration recreates the same ids. |
| `units`, `expr` | Units (mm, cm, m, in, ft, deg, rad), dimension algebra, the expression parser and evaluator. |
| `params` | User and model parameters, the dependency graph, cycle detection. |
| `component` | The component tree: one root, occurrences with placements. |
| `sketch` | Sketch entities, constraints and dimensions as the document stores them; profile detection. |
| `feature` | Typed inputs of every timeline feature. |
| `naming` | Persistent references to faces, edges and vertices. |
| `history` | Reversible changes and the undo stack. |
| `document` | `Document`, the public editing API. |

## Parameters and expressions

Every numeric input is a parameter. User parameters are named by the user; model
parameters (`d1`, `d2`, ...) are created for feature inputs and sketch dimensions and are
owned by the feature that first uses them. Expressions support `+ - * / ^`, parentheses,
unit suffixes (`10 mm`, `2 in`, `45 deg`), references to other parameters, the constants
`pi` and `e`, and `sqrt abs min max floor ceil round sin cos tan asin acos atan atan2 exp
ln log pow`.

Dimensions are checked: adding a length to an angle, or using an area where a length is
needed, is an error. As in Fusion 360, a number written without a unit takes the unit of
its context: `2` in a parameter whose unit is inches is 2 in, `width + 2` adds 2 of that
unit, and `sin(30)` reads 30 as degrees.

Parameters reference each other by name. An edit that would make a parameter depend on
itself (directly or through others) is rejected with the cycle path. A loaded file that
already contains a cycle evaluates the cycle's members to a `Cycle` error and everything
downstream of them to an `Upstream` error, instead of hanging. Renaming a parameter
rewrites every expression that referenced it, keeping the rest of the text as typed.

## Timeline

The timeline is an ordered list of features shared by the whole design; each feature
records the component it belongs to. The **marker** splits it into active features (before
the marker) and rolled-back ones. New features are inserted at the marker. A feature may
only reference features before it: inserting, editing or reordering into a position where
that does not hold is refused, as is moving a feature across the marker. Suppressed
features stay in place but are skipped by regeneration. Deleting a feature keeps its
dependents, which report an error on the next regeneration, as Fusion does.

## Undo and redo

Every edit is a primitive `Change` (insert feature, replace parameters, set marker, ...)
whose `apply` returns its exact inverse. The undo stack stores those inverses, not
snapshots. `begin_group`/`end_group` and `transaction` bundle the changes of one user
action; a failing transaction rolls back everything it did. Regeneration results are
derived data and are not part of the history.

## Persistent naming

Kernel face and edge handles change every time the timeline is regenerated, so features
never store them. Features store a `TopoRef`: a **key** describing how the entity was
made, plus a **fingerprint** of its geometry when it was picked.

### Keys

- **Faces**: `FaceKey { feature, role }`, where `feature` is the feature that created the
  face and `role` says why:
  - `Generated(StartCap | EndCap)`: the caps of an extrude or revolve.
  - `Generated(Side { curve, segment })`: the face swept from sketch curve `curve`.
    Sketch entity ids are stable, so this survives the solver moving the curve.
  - `Generated(Hole { instance, part })`: face `part` of hole number `instance`.
  - `FromEdge { edge, role: Fillet | Chamfer }`: the face that replaced an edge.
  - `FromFace { face, role: ShellOffset | Mirror }`: a face derived from another face.
  - `Copy { source, instance }`: a pattern, mirror or copy instance of another face.
- **Edges**: `EdgeKey { faces }`, the sorted set of keys of the one or two faces the edge
  separates. "The edge between the end cap of Extrude1 and the side swept from curve S4."
- **Vertices**: `VertexKey { faces }`, the sorted set of keys of the faces meeting there.

A face that a later feature only trims or moves keeps its key. Kernels report this through
the shape history of `docs/adr/0001`: `modified` (input → output, same key), `generated`
(new entity and its origin, new key under the current feature) and `deleted`. Edge and
vertex keys are rebuilt from face adjacency after every operation, so an edge stays named
as long as both of its faces do, however its own geometry changes.

### Fingerprints

When several entities share a key (a face split in two by a cut, two seam edges of a
cylinder, the edges of a face whose neighbour was split), the reference picks the
candidate whose fingerprint is closest to the stored one. A fingerprint holds the
centroid, the normal (faces) or tangent (edges), and the area or length. Direction is
compared up to sign.

### Resolution and failure modes

Resolving a reference against the current bodies:

1. Find every entity with exactly the stored key. One match: use it. Several: take the
   closest fingerprint.
2. No exact match: look for entities whose key shares the creating feature (faces) or one
   adjacent face key (edges), and accept the closest fingerprint if it is near enough. The
   feature succeeds with a warning ("reference repaired") so the user can re-pick it.
3. Otherwise the feature fails with "reference lost", naming the missing entity, and the
   user re-picks it.

Known limits: a face split into pieces that move far apart may resolve to the wrong piece
after a large edit (the fingerprint is the only discriminator); merged coplanar faces take
the smallest of their input keys; and a profile curve deleted from a sketch loses every
face swept from it.

## Kernel and sketch boundaries

`c360-kernel` and `c360-sketch` are developed in parallel. Until their APIs settle, the
model defines the small traits it needs (a sketch solver now, a feature kernel shaped on
ADR 0001's `ShapeHistory` next) and the concrete implementations are adapted to them.
