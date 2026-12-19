#!/usr/bin/env bash
# Build Recwind.app and a .dmg. Must run on macOS (iconutil, hdiutil, codesign).
#   build-app.sh <version> <path/to/recwind> [<dir with ffmpeg and ffprobe>]
# Output: dist/Recwind-<version>-macos.dmg
set -euo pipefail
version="${1:?version}"; binary="${2:?binary}"; ffdir="${3:-}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
dist="$root/dist"; app="$dist/Recwind.app"; stage="$dist/dmg"

rm -rf "$app" "$stage"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$stage"
install -m755 "$binary" "$app/Contents/MacOS/recwind"
sed "s/@VERSION@/$version/g" "$root/packaging/macos/Info.plist.in" > "$app/Contents/Info.plist"

# icon: a 1024 px PNG -> .icns
iconset="$dist/recwind.iconset"; rm -rf "$iconset"; mkdir -p "$iconset"
for s in 16 32 128 256 512; do
  sips -z $s $s "$root/packaging/icon/recwind-macos.png" --out "$iconset/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) "$root/packaging/icon/recwind-macos.png" --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/recwind.icns"

# bundled ffmpeg, if given (found at ../Resources by the app); otherwise Homebrew's is used
if [ -n "$ffdir" ]; then
  install -m755 "$ffdir/ffmpeg" "$ffdir/ffprobe" "$app/Contents/Resources/"
  "$root/packaging/ci/ffmpeg-notice.sh" "$ffdir/ffmpeg" > "$app/Contents/Resources/FFMPEG-SOURCE.txt"
fi
install -m644 "$root/LICENSE" "$app/Contents/Resources/LICENSE"

# ad-hoc signature: required for the binary to run on Apple Silicon. It is NOT a Developer ID
# signature, so Gatekeeper still asks the user to confirm on first launch (right-click > Open).
codesign --force --deep --sign - "$app"

cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
cat > "$stage/README.txt" <<EOF
Recwind is free software under the GNU GPL v3 or later (see LICENSE inside the app).
Drag Recwind to Applications. The first time, right-click it and choose Open
(the app is not signed with an Apple Developer ID).
${ffdir:-This build does not include ffmpeg: install it with  brew install ffmpeg}
EOF
hdiutil create -volname "Recwind" -srcfolder "$stage" -ov -format UDZO "$dist/Recwind-$version-macos.dmg" >/dev/null
echo "$dist/Recwind-$version-macos.dmg"
