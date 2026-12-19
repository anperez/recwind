#!/usr/bin/env bash
# Regenerate every icon from recwind-source.png (square artwork without transparency). Needs ImageMagick 7.
#   recwind-<size>.png   rounded corners, edge to edge: Linux, the window icon, the README, the repository avatar
#   recwind-macos.png    1024 px with the margin macOS icons have around their body (824 px)
#   recwind.ico          the Windows executable
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT

# a 1024 px master with rounded corners (the radius is 22.5% of the side, as in macOS icons)
magick recwind-source.png -resize 1024x1024 \
  \( -size 1024x1024 xc:black -fill white -draw 'roundrectangle 0,0 1023,1023 230,230' \) \
  -alpha off -compose CopyOpacity -composite -strip "$tmp/master.png"

for s in 512 256 128 64 48; do
  magick "$tmp/master.png" -resize ${s}x${s} -strip "recwind-$s.png"
done
magick "$tmp/master.png" -resize 824x824 -background none -gravity center -extent 1024x1024 -strip recwind-macos.png
magick "$tmp/master.png" -define icon:auto-resize=256,128,64,48,32,24,16 recwind.ico
