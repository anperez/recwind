#!/usr/bin/env bash
# Print the text that goes next to a bundled ffmpeg: what it is, its license, and where its source code is.
#   ffmpeg-notice.sh <path/to/ffmpeg> [<build description>]
# The second argument is for a build that cannot be run on this machine (the Windows one), whose version is
# then not asked from the binary.
# GPL builds must come with an offer of the source, so every bundled package carries this note.
set -uo pipefail
ff="${1:?path to ffmpeg}"
version="${2:-$("$ff" -version 2>/dev/null | head -1 || true)}"
cat <<TXT
This folder contains ffmpeg and ffprobe, which Recwind runs as separate programs.

  ${version:-ffmpeg (version unknown)}

They are a build made by the FFmpeg-Builds project with the options --enable-gpl and
--enable-libx264, so they are licensed under the GNU General Public License (see the LICENSE files here).
The libraries inside keep their own licenses, which are listed in ffmpeg's -L option:  ffmpeg -L

Source code and build scripts:
  FFmpeg:   https://ffmpeg.org/download.html   (the revision is the "g<hash>" in the version above)
  The build: https://github.com/FFmpeg-Builds/FFmpeg-Builds  (scripts and the exact versions of every library)

You can also write to the person who gave you this package and ask for a copy of the source code;
or replace these two files with any other ffmpeg and ffprobe: Recwind uses whichever it finds first here.
TXT
