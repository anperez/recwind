#!/usr/bin/env bash
# Build the Windows zip (run on Linux; the exe comes from the Windows runner).
#   build-zip.sh <version> <path/to/recwind.exe> [<dir with ffmpeg.exe and ffprobe.exe>]
# With the third argument ffmpeg is bundled in ./ffmpeg, which is where Recwind looks for it first.
# Output: dist/recwind-<version>-windows-x86_64[-bundled].zip
set -euo pipefail
version="${1:?version}"; exe="${2:?recwind.exe}"; ffdir="${3:-}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
name="recwind-$version-windows-x86_64${ffdir:+-bundled}"
stage="$root/dist/$name"

rm -rf "$stage"; mkdir -p "$stage" "$root/dist"
install -m755 "$exe" "$stage/recwind.exe"
install -m644 "$root/LICENSE" "$stage/LICENSE"
if [ -n "$ffdir" ]; then
  mkdir -p "$stage/ffmpeg"
  install -m755 "$ffdir/ffmpeg.exe" "$ffdir/ffprobe.exe" "$stage/ffmpeg/"
  for f in "$ffdir"/../LICENSE* "$ffdir"/LICENSE*; do [ -f "$f" ] && cp "$f" "$stage/ffmpeg/" || true; done
  "$root/packaging/ci/ffmpeg-notice.sh" "$ffdir/ffmpeg.exe" "${FFMPEG_DESCRIPTION:-ffmpeg, win64-gpl build downloaded on $(date -u +%F)}" > "$stage/ffmpeg/SOURCE.txt"
fi
cat > "$stage/README.txt" <<TXT
Recwind $version

Unzip the folder anywhere and run recwind.exe. Nothing is installed.
Recwind is free software under the GNU GPL v3 or later (see LICENSE).
${ffdir:+ffmpeg is bundled in .\\ffmpeg (GPL build): its license texts and where to get its source code are in that folder (SOURCE.txt).}${ffdir:-Needs ffmpeg.exe and ffprobe.exe: put them in a folder called ffmpeg next to recwind.exe, or anywhere in your PATH.}

The Windows version is experimental: it has not been tested widely. If your capture card does not show up,
open a command prompt and run   ffmpeg -list_devices true -f dshow -i dummy   to see the names Windows gives it.
TXT
(cd "$root/dist" && rm -f "$name.zip" && zip -qr "$name.zip" "$name")
echo "$root/dist/$name.zip"; ls -la "$root/dist/$name.zip" | awk '{printf "%.1f MB\n", $5/1e6}'
