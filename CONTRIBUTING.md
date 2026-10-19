# Contributing

These conventions apply to every change, human or agent.

## Branches and PRs

- Branch from `main`. Name branches `<area>/<short-topic>`, where area is the crate or
  concern, e.g. `kernel/extrude`, `sketch/solver-newton`, `ci/msrv-job`, `docs/adr-0003`.
- Keep PRs small and single-purpose: aim for under ~600 changed lines of non-generated code.
  Split large features into a stack of reviewable PRs.
- Open PRs as drafts until CI is green.
- PR descriptions say what changed (before/after), why, and how it was tested.

## Architecture

- Respect the layering in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): **lower crates never
  depend on higher ones.** A PR that adds an upward dependency is rejected.
- Add external dependencies to `[workspace.dependencies]` in the root `Cargo.toml` and use
  `dep.workspace = true` in crates. Keep layers 0–4 (`core-math` … `model`) dependency-light;
  justify every new dependency there in the PR.
- New dependencies must pass `cargo deny check` (permissive licenses only, see `deny.toml`).
- Significant design decisions get an ADR in `docs/adr/NNNN-title.md`.

## Code

- Rust edition 2024. The toolchain is pinned in `rust-toolchain.toml`; the MSRV is
  `rust-version` in `Cargo.toml`.
- `cargo fmt --all` before committing. `rustfmt.toml` is the style.
- `cargo clippy --workspace --all-targets -- -D warnings` must be clean. Do not silence a lint
  with `#[allow]` without a comment saying why.
- **No `unsafe` without a `// SAFETY:` comment** explaining why it is sound. Clippy's
  `undocumented_unsafe_blocks` is denied workspace-wide.
- All modeling math is `f64` via `c360_core_math`. Compare geometry with `Tolerance`, never
  `==` on floats. Only `render` converts to `f32`.
- Library crates return errors (`thiserror` enums), they do not panic on bad user input or
  malformed files. `unwrap`/`expect` are fine in tests and for true invariants (with a
  message).
- Every public item has a doc comment.
- `no_std` is **not** a goal; use `std` freely.

## Tests

- **Every PR that changes behaviour includes tests.** Unit tests live next to the code
  (`#[cfg(test)] mod tests`); cross-crate tests go in `crates/<name>/tests/`.
- Geometry and kernel code should test degenerate and near-tolerance cases, not just the
  happy path.
- Tests must not need a GPU or a display; CI runs headless.

## Checks to run locally

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check        # cargo install cargo-deny
```
