#!/usr/bin/env bash
# Build dependencies on a Debian/Ubuntu runner. Runs as root or with sudo.
set -euo pipefail
SUDO=""; [ "$(id -u)" -ne 0 ] && SUDO="sudo"
$SUDO apt-get update -qq
# libasound2-dev: needed to link the audio.
# libfontconfig-dev, libwayland-dev, libx11-xcb-dev, libxkbcommon-x11-dev: needed by GPUI.
# ffmpeg: the tests run against a real ffmpeg.
$SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
  build-essential pkg-config libasound2-dev libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev ffmpeg curl ca-certificates xz-utils python3 git
