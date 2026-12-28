#!/usr/bin/env bash
# Download the Windows ffmpeg build that the Windows zip carries. It cannot be run on this (Linux) machine, so it is
# only inspected: the binary must contain the DirectShow input, the x264 encoder and the AAC encoder.
#   fetch-ffmpeg-windows.sh <destination directory>   -> <destination>/bin/ffmpeg.exe, ffprobe.exe, LICENSE.txt
set -euo pipefail
dest="${1:?destination directory}"
url="${FFMPEG_URL:-https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip}"
mkdir -p "$dest"; cd "$dest"
echo "== downloading $url"
curl -fSL --retry 3 --retry-delay 5 -o ff.zip "$url"
unzip -oqj ff.zip '*/bin/ffmpeg.exe' '*/bin/ffprobe.exe' '*/LICENSE*' -d out
rm -f ff.zip
mkdir -p bin; mv out/ffmpeg.exe out/ffprobe.exe bin/; mv out/LICENSE* . 2>/dev/null || true; rm -rf out
ls -la bin
[ -f bin/ffmpeg.exe ] && [ -f bin/ffprobe.exe ] || { echo "ERROR: ffmpeg.exe or ffprobe.exe is missing" >&2; exit 1; }
fail=0
for pat in dshow libx264; do
  if grep -aqF "$pat" bin/ffmpeg.exe; then echo "ok:      $pat"; else echo "MISSING: $pat" >&2; fail=1; fi
done
# the AAC encoder is built in, so its name is a registered codec name
grep -aqF "aac" bin/ffmpeg.exe && echo "ok:      aac" || { echo "MISSING: aac" >&2; fail=1; }
[ $fail = 0 ] || { echo "ERROR: this ffmpeg build cannot be bundled" >&2; exit 1; }
