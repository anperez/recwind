#!/usr/bin/env bash
# Install Recwind for the current user (no root needed).
#   ./install.sh            -> ~/.local
#   PREFIX=/usr/local sudo -E ./install.sh
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"
opt="$prefix/opt/recwind"

rm -rf "$opt"
mkdir -p "$opt" "$prefix/bin" "$prefix/share/applications"
cp -a "$here/recwind" "$opt/"
[ -d "$here/ffmpeg" ] && cp -a "$here/ffmpeg" "$opt/"   # bundled ffmpeg, if this tarball has one
ln -sf "$opt/recwind" "$prefix/bin/recwind"

sed "s|^Exec=.*|Exec=$opt/recwind %f|" "$here/app.recwind.Recwind.desktop" > "$prefix/share/applications/app.recwind.Recwind.desktop"
icons="$prefix/share/icons/hicolor"
for s in 48 64 128 256 512; do
  install -Dm644 "$here/icons/$s.png" "$icons/${s}x$s/apps/app.recwind.Recwind.png"
done
rm -f "$icons/scalable/apps/app.recwind.Recwind.svg"   # the icon of versions up to 1.1.0, which would win over the new one
command -v update-desktop-database >/dev/null && update-desktop-database "$prefix/share/applications" 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$icons" 2>/dev/null || true

echo "Installed to $opt (command: $prefix/bin/recwind)"
if [ ! -d "$here/ffmpeg" ] && ! command -v ffmpeg >/dev/null; then
  echo "NOTE: ffmpeg was not found. Install it (apt install ffmpeg / dnf install ffmpeg) or use the *-bundled tarball."
fi
