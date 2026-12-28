#!/usr/bin/env bash
# Download the static ffmpeg build that the "bundled" packages carry, and check that it can do what
# Recwind needs: V4L2 and PulseAudio inputs (to capture), and the libx264 and AAC encoders.
#   fetch-ffmpeg.sh <destination directory>      -> <destination>/bin/ffmpeg and ffprobe
# FETCH_ONLY=1 skips the checks (they run the downloaded binary).
set -euo pipefail
dest="${1:?destination directory}"
# The build must match the machine: a runner can be x86_64 or ARM (a wrong one fails with "Exec format error")
arch="$(uname -m)"
case "$arch" in
  x86_64|amd64)  asset="linux64" ;;
  aarch64|arm64) asset="linuxarm64" ;;
  *) echo "ERROR: no static ffmpeg build is known for the architecture '$arch'" >&2; exit 1 ;;
esac
echo "== this machine: $(uname -m) -> using the $asset build"
url="${FFMPEG_URL:-https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-$asset-gpl.tar.xz}"

mkdir -p "$dest"
cd "$dest"
echo "== downloading $url"
curl -fSL --retry 3 --retry-delay 5 -o ff.tar.xz "$url"
ls -la ff.tar.xz
echo "== extracting only ffmpeg and ffprobe (ffplay is not needed and is a third of the size)"
df -h . | tail -1
tar -xf ff.tar.xz --strip-components=1 --wildcards '*/bin/ffmpeg' '*/bin/ffprobe' '*/LICENSE*'
rm -f ff.tar.xz
ls -la bin
df -h . | tail -1
[ -x bin/ffmpeg ] && [ -x bin/ffprobe ] || { echo "ERROR: bin/ffmpeg or bin/ffprobe is missing from the archive" >&2; exit 1; }

if [ "${FETCH_ONLY:-}" = "1" ]; then echo "(checks skipped)"; exit 0; fi

echo "== version"
./bin/ffmpeg -hide_banner -version | head -3
./bin/ffmpeg -hide_banner -devices > devices.txt 2>&1 || true
./bin/ffmpeg -hide_banner -encoders > encoders.txt 2>&1 || true
echo "== input/output devices it was built with"; cat devices.txt

fail=0
check() { # <what> <file> <pattern>
  if grep -qE "$3" "$2"; then echo "ok:      $1"; else echo "MISSING: $1  (no match for '$3' in $2)" >&2; fail=1; fi
}
# the flags column is "D" (can read) plus "E" (can also write); the name may be a list: video4linux2,v4l2
check "V4L2 capture input"    devices.txt  '^ *D[E ] +[^ ]*v4l2'
check "PulseAudio input"      devices.txt  '^ *D[E ] +pulse( |$)'
check "libx264 encoder"       encoders.txt ' libx264 '
check "AAC encoder"           encoders.txt ' aac '
[ $fail = 0 ] || { echo "ERROR: this ffmpeg build cannot be bundled" >&2; exit 1; }
echo "all requirements met"
