#!/usr/bin/env bash
# Build a Clone 360 AppImage from an already-compiled binary.
#
#   packaging/appimage/build-appimage.sh <path/to/clone-360> <output-dir>
#
# Example:
#   cargo build --release --locked
#   packaging/appimage/build-appimage.sh target/release/clone-360 dist/
#
# The binary links only against glibc, libm and libgcc_s; winit and wgpu dlopen() the X11,
# Wayland, xkbcommon, Vulkan and EGL libraries at runtime, so nothing is bundled and the host's
# graphics drivers are used. Build on the oldest glibc you want to support (CI uses
# Ubuntu 22.04).
#
# Environment variables (all optional):
#   VERSION           version in the file name (default: from the workspace Cargo.toml)
#   ARCH              target architecture (default: uname -m)
#   APPIMAGETOOL      path to an appimagetool executable; otherwise `appimagetool` on PATH is
#                     used, otherwise the pinned release below is downloaded and verified
#                     (x86_64 hosts only)
#   APPIMAGE_RUNTIME  path to a type2 runtime file, passed as --runtime-file so appimagetool
#                     does not download one
#   THIRD_PARTY       path to THIRD-PARTY-LICENSES.txt (from cargo-about, see
#                     packaging/licenses/); bundled with LICENSE-MIT and LICENSE-APACHE
#   UPDATE_INFO       AppImage update information, e.g.
#                     "gh-releases-zsync|truemar14|clone-360|latest|Clone_360-*-x86_64.AppImage.zsync"
set -euo pipefail

app_id=io.github.truemar14.Clone360
bin_name=clone-360

# Pinned appimagetool release. Bump the version and hash together.
appimagetool_version=1.9.1
appimagetool_url="https://github.com/AppImage/appimagetool/releases/download/${appimagetool_version}/appimagetool-x86_64.AppImage"
appimagetool_sha256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0

usage() {
    echo "usage: $0 <path/to/$bin_name> <output-dir>" >&2
    exit 2
}

[[ $# -eq 2 ]] || usage
binary="$1"
out_dir="$2"
[[ -f "$binary" && -x "$binary" ]] || { echo "error: '$binary' is not an executable file" >&2; exit 1; }

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$here/../.." && pwd)"
linux_dir="$repo_root/packaging/linux"

arch="${ARCH:-$(uname -m)}"
if [[ -z "${VERSION:-}" ]]; then
    # First `version = "..."` in the root manifest is [workspace.package].version.
    VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$repo_root/Cargo.toml" | head -n1)"
fi
[[ -n "$VERSION" ]] || { echo "error: could not determine VERSION" >&2; exit 1; }

mkdir -p "$out_dir"
out_dir="$(cd "$out_dir" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# --- Locate or fetch appimagetool -----------------------------------------------------------
tool="${APPIMAGETOOL:-}"
if [[ -n "$tool" ]]; then
    tool="$(realpath "$tool")"
elif command -v appimagetool >/dev/null 2>&1; then
    tool="$(command -v appimagetool)"
fi
if [[ -z "$tool" ]]; then
    if [[ "$(uname -m)" != x86_64 ]]; then
        echo "error: no appimagetool on PATH and no pinned download for $(uname -m); set APPIMAGETOOL" >&2
        exit 1
    fi
    tool="$work/appimagetool"
    echo "Downloading appimagetool $appimagetool_version"
    curl --fail --location --silent --show-error --output "$tool" "$appimagetool_url"
    echo "$appimagetool_sha256  $tool" | sha256sum --check --quiet -
    chmod +x "$tool"
fi
# appimagetool is itself an AppImage; extract-and-run avoids needing FUSE (containers, CI).
export APPIMAGE_EXTRACT_AND_RUN=1

# --- Assemble the AppDir --------------------------------------------------------------------
appdir="$work/AppDir"
install -Dm755 "$binary" "$appdir/usr/bin/$bin_name"
install -Dm644 "$linux_dir/$app_id.desktop" "$appdir/usr/share/applications/$app_id.desktop"
install -Dm644 "$linux_dir/$app_id.metainfo.xml" "$appdir/usr/share/metainfo/$app_id.metainfo.xml"
install -Dm644 "$linux_dir/$app_id.mime.xml" "$appdir/usr/share/mime/packages/$app_id.xml"
cp -r "$linux_dir/icons" "$appdir/usr/share/"
doc="$appdir/usr/share/doc/$bin_name"
install -Dm644 -t "$doc" "$repo_root/LICENSE-MIT" "$repo_root/LICENSE-APACHE"
[[ -n "${THIRD_PARTY:-}" ]] && install -Dm644 "$THIRD_PARTY" "$doc/THIRD-PARTY-LICENSES.txt"

# appimagetool wants the desktop file and icon at the AppDir root too.
ln -s "usr/share/applications/$app_id.desktop" "$appdir/$app_id.desktop"
ln -s "usr/share/icons/hicolor/256x256/apps/$app_id.png" "$appdir/$app_id.png"
ln -s "$app_id.png" "$appdir/.DirIcon"

cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
# AppImage entry point: run the bundled binary with the user's arguments.
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/clone-360" "$@"
EOF
chmod 755 "$appdir/AppRun"

# --- Build ----------------------------------------------------------------------------------
output="$out_dir/Clone_360-${VERSION}-${arch}.AppImage"
# Skip appimagetool's own AppStream check: it needs a recent appstreamcli, and the metainfo is
# validated on its own (`appstreamcli validate --no-net packaging/linux/*.metainfo.xml`).
args=(--no-appstream)
[[ -n "${APPIMAGE_RUNTIME:-}" ]] && args+=(--runtime-file "$APPIMAGE_RUNTIME")
[[ -n "${UPDATE_INFO:-}" ]] && args+=(--updateinformation "$UPDATE_INFO")

# Run from the output directory: with UPDATE_INFO set and zsyncmake installed, appimagetool
# writes the .zsync file for delta updates into the current directory.
(cd "$out_dir" && ARCH="$arch" "$tool" "${args[@]}" "$appdir" "$output")
echo "Built $output"
