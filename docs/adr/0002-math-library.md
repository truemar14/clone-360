# ADR 0002: Math library for the kernel (glam vs nalgebra)

- Status: Proposed
- Date: 2026-10-19
- Deciders: Mariyan (owner), Claude (drafting)
- Related: [ADR 0001: Geometry kernel](0001-geometry-kernel.md)

## Context

The `core-math`, `geometry`, `topology`, `kernel` and `sketch` crates need a
linear algebra foundation. The requirements of a B-rep CAD kernel are not the
requirements of a game engine:

1. **f64 everywhere.** Model coordinates span from micrometre features to
   multi-metre assemblies; the linear resolution is 1e-6 mm over
   a size box of 1e6 mm (see ADR 0001, "Tolerance model"). f32 (about 7 significant digits) is not usable for
   geometry, only for the GPU.
2. **Fixed small types.** 2D/3D points and vectors, 3x3/4x4 matrices,
   rigid and affine transforms, quaternions. These sit on every hot path.
3. **Homogeneous 4D points** for rational NURBS (control points stored as
   `(wx, wy, wz, w)`).
4. **Real linear algebra.** Least-squares curve and surface fitting (NURBS
   approximation, offset approximation, fillet surface fitting), Newton
   iterations for point inversion and surface-surface intersection marching
   (2x2 to 4x4 Jacobians), and the sketch constraint solver (Jacobians of
   dozens to thousands of unknowns: LU, QR, SVD for rank and DOF analysis).
5. **Dynamic sizes.** NURBS degree and control-net size are runtime values;
   the constraint system grows with the sketch.

## Options

### glam 0.34

Inspected `glam-0.34.1` from crates.io.

- Provides f64 types behind the default `f64` feature: `DVec2`, `DVec3`,
  `DVec4`, `DMat2`, `DMat3`, `DMat4`, `DQuat`, `DAffine2`, `DAffine3`
  (`src/f64/`).
- SIMD is only implemented for f32 (`src/f32/{sse2,neon,wasm,coresimd}`);
  `src/f64/` has no SIMD module, so the f64 types are plain scalar code. The
  main performance argument for glam does not apply to a kernel that must be
  f64.
- Fixed dimensions 2, 3 and 4 only. No dynamic vectors or matrices, no
  decompositions (no LU, QR, SVD, eigen solvers), no generic scalar type.
- Very fast to compile, tiny API, first-class `bytemuck` support, which is
  exactly what the renderer wants for f32 GPU uniforms.

### nalgebra 0.35

Inspected `nalgebra-0.35.0` from crates.io.

- Generic over scalar type (`f64`, `f32`, and custom types such as interval or
  dual numbers) and over dimension (const generics `SVector<f64, 4>`, plus
  runtime-sized `DVector` / `DMatrix`).
- Geometry types: `Point3<f64>`, `Vector3<f64>`, `Isometry3`, `Similarity3`,
  `Affine3`, `Projective3`, `UnitQuaternion`, `Rotation3`.
- Decompositions in `src/linalg/`: LU, full-pivot LU, QR, column-pivot QR,
  Cholesky, SVD (with fast 2x2/3x3 paths), symmetric eigen, Schur,
  Hessenberg, bidiagonal, UDU.
- Dense only for large problems; sparse matrices live in the separate
  `nalgebra-sparse` crate.
- Slower to compile and more verbose generic error messages.
- Its `convert-glam0xx` features currently stop at glam 0.33, so automatic
  conversion lags glam releases.

### Ecosystem precedent

- Fornjot (`fj-core`) built on `nalgebra`, plus `parry3d-f64`, `robust` and
  `spade` (checked in its `crates/fj/Cargo.toml`).
- truck uses `cgmath` 0.18 (`truck-base/Cargo.toml`), which is generic over
  scalar but unmaintained and also has no decompositions; truck carries its
  own `matext4cgmath` helpers to fill the gap.
- opencascade-rs exposes `glam` at its API surface, because it only passes
  coordinates across to OCCT, which does all the math in C++.

## Decision

**Use `nalgebra` (f64) as the math foundation of `core-math` and everything
below the renderer. Use `glam` (f32) only inside `render` for GPU-facing data.**

Details:

- `core-math` defines the project's vocabulary as type aliases over nalgebra
  so call sites stay short and a later swap stays local:
  `Point2 = nalgebra::Point2<f64>`, `Point3`, `Vector2`, `Vector3`,
  `Matrix3`, `Matrix4`, `Transform3 =
  nalgebra::Affine3<f64>`, `Rigid3 = nalgebra::Isometry3<f64>`,
  `UnitVector3 = nalgebra::Unit<Vector3>`. Scalar is `f64` and is not
  generic at the public API. The scaffold (PR #1) implements these
  aliases. `Vector4`, for homogeneous NURBS control points, is to be added
  with the NURBS work.
- Tolerance constants and comparison helpers (`Tolerance` with its
  `points_coincide` and `parallel` methods) live in `core-math` next to these aliases (ADR 0001 defines their values).
- Robust orientation and incircle predicates come from the `robust` crate
  (Shewchuk's adaptive predicates), wrapped in `core-math`.
- `render` converts `Point3`/`Matrix4` to `glam::Vec3`/`Mat4` at the upload
  boundary by hand (a few `From`-style helpers), after subtracting a camera-
  relative origin in f64 to avoid f32 jitter on large models. We do not
  enable nalgebra's `convert-glam` feature, so the two crates can upgrade
  independently.
- If the sketch solver outgrows dense nalgebra (large sparse systems), it can
  adopt `nalgebra-sparse` or `faer` locally in the `sketch` crate without
  changing `core-math`.

## Consequences

- Positive: one f64 library covers small fixed types, homogeneous NURBS
  points, Newton solves, least-squares fitting and the constraint solver; no
  hand-written decompositions.
- Positive: the kernel gives up nothing in speed, since glam's f64 types are
  scalar anyway.
- Negative: longer compile times for crates that use nalgebra generics
  heavily; mitigated by keeping the public API on concrete `f64` aliases.
- Negative: two math crates in the dependency tree (nalgebra in the kernel,
  glam in the renderer). The boundary is one small conversion module.
