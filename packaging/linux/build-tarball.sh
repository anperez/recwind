#!/usr/bin/env bash
# Build a Linux tarball.
#   build-tarball.sh <version> <path/to/recwind> [<dir with ffmpeg and ffprobe>]
# With the third argument the ffmpeg binaries are bundled (stripped), so nothing else is needed.
# Output: dist/recwind-<version>-linux-<arch>[-bundled].tar.gz
set -euo pipefail
version="${1:?version}"; binary="${2:?binary}"; ffdir="${3:-}"
arch="$(uname -m)"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
name="recwind-$version-linux-$arch${ffdir:+-bundled}"
stage="$root/dist/$name"

rm -rf "$stage"; mkdir -p "$stage" "$root/dist"
install -m755 "$binary" "$stage/recwind"
strip --strip-unneeded "$stage/recwind" 2>/dev/null || true
install -m755 "$root/packaging/linux/install.sh" "$stage/install.sh"
install -m644 "$root/LICENSE" "$stage/LICENSE"
install -m644 "$root/packaging/app.recwind.Recwind.desktop" "$stage/"
mkdir -p "$stage/icons"
for s in 48 64 128 256 512; do install -m644 "$root/packaging/icon/recwind-$s.png" "$stage/icons/$s.png"; done

if [ -n "$ffdir" ]; then
  mkdir -p "$stage/ffmpeg"
  for t in ffmpeg ffprobe; do
    install -m755 "$ffdir/$t" "$stage/ffmpeg/$t"
    strip --strip-unneeded "$stage/ffmpeg/$t" 2>/dev/null || true
  done
  # the ffmpeg build is GPL: ship its license text with it
  for f in "$ffdir"/../LICENSE* "$ffdir"/LICENSE*; do [ -f "$f" ] && cp "$f" "$stage/ffmpeg/" || true; done
  "$root/packaging/ci/ffmpeg-notice.sh" "$ffdir/ffmpeg" > "$stage/ffmpeg/SOURCE.txt"
fi

cat > "$stage/README.txt" <<EOF
Recwind $version

Run ./install.sh to install for your user, or just run ./recwind from this folder.
Recwind is free software under the GNU GPL v3 or later (see LICENSE).
${ffdir:+ffmpeg is bundled in ./ffmpeg (GPL build): its license texts and where to get its source code are in that folder (SOURCE.txt).}${ffdir:-Needs ffmpeg and ffprobe installed on the system (apt install ffmpeg / dnf install ffmpeg).}
Needs the ALSA client library (libasound.so.2), which every desktop has.
EOF

tar --owner=0 --group=0 --sort=name -C "$root/dist" -czf "$root/dist/$name.tar.gz" "$name"
echo "$root/dist/$name.tar.gz"
ls -la "$root/dist/$name.tar.gz" | awk '{printf "%.1f MB\n", $5/1e6}'
