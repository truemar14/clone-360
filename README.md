# Clone 360

A Fusion-360-class parametric CAD application written in Rust. Linux is the first-class
platform; Windows and macOS are supported from the same code base.

> **Status:** early scaffold. The workspace, crate boundaries, CI and an empty viewport
> window exist; modeling features are being built crate by crate.

## Vision

- **Parametric solid modeling** with a feature timeline: sketch, extrude, revolve, sweep,
  loft, fillet, chamfer, shell, booleans, all editable after the fact.
- **Constraint-driven sketching** with a real 2D solver.
- **B-rep kernel** written in Rust, behind a trait so it can be swapped or cross-checked.
- **Assemblies** with components and joints.
- **Interoperability**: STEP, STL, OBJ and a versioned native project format.
- **CAM** (toolpaths, G-code) later.
- **Native performance** on wgpu (Vulkan / DX12 / Metal), no browser, no account required.

## Architecture

Layered crates; lower layers never depend on higher ones. Full details and the rationale
for each decision are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

```
core-math → geometry → topology → kernel → model → io / render / ui → app
                 └→ sketch ──────────────────↗
```

| Crate | Package | Responsibility |
|---|---|---|
| [`crates/core-math`](crates/core-math) | `c360-core-math` | `f64` vectors, matrices, transforms, tolerances, exact predicates (nalgebra) |
| [`crates/geometry`](crates/geometry) | `c360-geometry` | Curves and surfaces: lines, arcs, NURBS, analytic surfaces |
| [`crates/topology`](crates/topology) | `c360-topology` | B-rep: vertices, edges, faces, shells, solids |
| [`crates/sketch`](crates/sketch) | `c360-sketch` | 2D sketch entities, constraints, solver API |
| [`crates/kernel`](crates/kernel) | `c360-kernel` | Modeling operations behind the `ModelingKernel` trait, B-rep tessellation |
| [`crates/model`](crates/model) | `c360-model` | Feature timeline, document, parameters, undo/redo |
| [`crates/io`](crates/io) | `c360-io` | STEP, STL, OBJ, native project files |
| [`crates/render`](crates/render) | `c360-render` | wgpu viewport, GPU mesh upload, picking |
| [`crates/ui`](crates/ui) | `c360-ui` | egui application shell |
| [`crates/cam`](crates/cam) | `c360-cam` | Manufacturing (stub) |
| [`crates/app`](crates/app) | `c360-app` | The `clone-360` binary |

## Building on Linux

1. Install Rust with [rustup](https://rustup.rs). The pinned toolchain in
   `rust-toolchain.toml` is installed automatically on first build.
2. Install the system libraries winit and wgpu use:

   ```sh
   # Debian / Ubuntu
   sudo apt install pkg-config libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
     libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev mesa-vulkan-drivers

   # Fedora
   sudo dnf install pkgconf libX11-devel libXcursor-devel libXrandr-devel libXi-devel \
     libxkbcommon-devel libxkbcommon-x11-devel wayland-devel vulkan-loader-devel mesa-vulkan-drivers

   # Arch
   sudo pacman -S pkgconf libx11 libxcursor libxrandr libxi libxkbcommon libxkbcommon-x11 \
     wayland vulkan-icd-loader
   ```

   A Vulkan driver is needed at runtime (Mesa for AMD/Intel, the proprietary driver for
   NVIDIA). Without one, wgpu falls back to OpenGL.

3. Build and run:

   ```sh
   cargo run            # debug build of the app
   cargo run --release  # optimised build
   cargo test --workspace
   ```

Both X11 and Wayland sessions are supported. To force X11 on Wayland, run with
`WAYLAND_DISPLAY= cargo run`.

## Building on Windows and macOS

Install Rust with rustup and run `cargo run`. No extra system packages are needed.

## Packaging

Desktop integration files and package recipes live in [`packaging/`](packaging); the app id is
`io.github.truemar14.Clone360`.

- `packaging/linux/`: `.desktop` entry, AppStream metainfo and the hicolor icon set (SVG plus
  rendered PNGs; re-render with `packaging/linux/render-icons.sh`).
- `packaging/appimage/build-appimage.sh`: builds an AppImage from a compiled binary.
- `packaging/flatpak/`: Flatpak manifest; see its [README](packaging/flatpak/README.md).
- [`.github/workflows/release.yml`](.github/workflows/release.yml): pushing a `v*` tag builds
  Linux (tar.gz, AppImage), Windows (zip) and macOS (`.app` in a tar.gz) packages and
  publishes them as a GitHub Release with SHA-256 checksums.

To build an AppImage locally (the pinned appimagetool is downloaded and verified unless one is
on `PATH`):

```sh
cargo build --release --locked
packaging/appimage/build-appimage.sh target/release/clone-360 dist/
./dist/Clone_360-*-x86_64.AppImage
```

## Logs and crash reports

Each run writes a log file, and a crash writes a report with the panic message, a
backtrace, the version, commit, OS, GPU and window system, and the last log lines. The next
start offers to report it on GitHub. **Help → About Clone 360** shows both locations and has
**Copy System Info** for bug reports.

| Platform | Folder |
|---|---|
| Linux | `$XDG_STATE_HOME/clone-360/` (default `~/.local/state/clone-360/`) |
| macOS | `~/Library/Logs/io.github.truemar14.Clone360/` |
| Windows | `%LOCALAPPDATA%\io.github.truemar14.Clone360\` |

Each run writes its own `clone-360-<time>-<pid>.log` (the newest five are kept) in `logs/`,
except on macOS, where logs sit directly in the folder above. Crash reports go in `crashes/`
(the newest 20 are kept). `RUST_LOG` sets the log level (`RUST_LOG=debug`), and
`C360_LOG_DIR` moves both folders. `C360_TEST_CRASH=1` makes the app panic right after its
window opens, to check that crash reports work.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

Release packages also contain `THIRD-PARTY-LICENSES.txt`, the licenses of the open-source
components built into the app, generated with
[cargo-about](https://github.com/EmbarkStudios/cargo-about) from `packaging/licenses/`.
