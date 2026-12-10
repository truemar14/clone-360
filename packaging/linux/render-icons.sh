#!/usr/bin/env bash
# Re-render the PNG app icons from the scalable SVG. Run after editing the SVG and commit the
# results. Needs rsvg-convert (Debian/Ubuntu: librsvg2-bin, Fedora: librsvg2-tools).
#
#   packaging/linux/render-icons.sh
set -euo pipefail

app_id=io.github.truemar14.Clone360
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
icons="$here/icons/hicolor"
svg="$icons/scalable/apps/$app_id.svg"

for size in 16 32 48 64 128 256 512; do
    mkdir -p "$icons/${size}x${size}/apps"
    rsvg-convert --width "$size" --height "$size" "$svg" \
        --output "$icons/${size}x${size}/apps/$app_id.png"
done

# The app embeds this one as its window icon.
cp "$icons/256x256/apps/$app_id.png" "$here/../icon-256.png"
echo "Rendered icons into $icons"
