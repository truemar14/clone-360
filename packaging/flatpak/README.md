# Flatpak

`io.github.truemar14.Clone360.yml` builds Clone 360 from this working tree on the
`org.freedesktop.Platform` 24.08 runtime with the `rust-stable` SDK extension. Flatpak builds
have no network access, so every crate in `Cargo.lock` is downloaded by flatpak-builder up
front from the list in `cargo-sources.json`, and cargo runs with `--offline`.

## 1. Generate `cargo-sources.json`

The file is generated from `Cargo.lock` and is not committed (it is in `.gitignore`), because
it goes stale whenever a dependency changes. Regenerate it before every build in which
`Cargo.lock` changed, using
[flatpak-cargo-generator](https://github.com/flatpak/flatpak-builder-tools/tree/master/cargo):

```sh
curl -LO https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/master/cargo/flatpak-cargo-generator.py
# Either let uv install the script's inline dependencies:
uv run flatpak-cargo-generator.py Cargo.lock -o packaging/flatpak/cargo-sources.json
# or use a virtualenv:
python3 -m venv .venv && .venv/bin/pip install aiohttp PyYAML tomlkit
.venv/bin/python flatpak-cargo-generator.py Cargo.lock -o packaging/flatpak/cargo-sources.json
```

Run it from the repository root.

## 2. Build and install

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
cd packaging/flatpak
flatpak-builder --user --install-deps-from=flathub --force-clean --install \
  build-dir io.github.truemar14.Clone360.yml
flatpak run io.github.truemar14.Clone360
```

To produce a single-file bundle instead of installing:

```sh
flatpak-builder --user --install-deps-from=flathub --force-clean --repo=repo \
  build-dir io.github.truemar14.Clone360.yml
flatpak build-bundle repo clone-360.flatpak io.github.truemar14.Clone360
```

## Notes

- `rust-toolchain.toml` is ignored inside the sandbox (there is no rustup); the `rust-stable`
  extension of the chosen runtime branch must be at least the workspace MSRV
  (`rust-version` in `Cargo.toml`). If it is older, move `runtime-version` to a newer branch
  (for example `'25.08'`).
- Permissions: Wayland with X11 fallback, GPU (`--device=dri`) and the home directory for
  opening and saving models. Once the app uses the XDG file-chooser portal for all file
  access, `--filesystem=home` can be dropped.
- For Flathub, swap the `dir` source for a `git` source pinned to a release tag and commit,
  and commit the generated `cargo-sources.json` to the Flathub repository.
