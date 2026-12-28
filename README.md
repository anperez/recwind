<p align="center"><img src="packaging/icon/recwind-256.png" alt="Recwind icon: a VHS tape with a REC light" width="160"></p>

# Recwind

> **This is the `gpui` branch, an experiment:** the same application with its interface drawn by
> [GPUI](https://www.gpui.rs), the framework of the Zed editor, instead of
> [egui](https://github.com/emilk/egui). Capturing, playback and exporting are the same code as in `main`,
> which is the version to use and the one the published packages are built from.
> See [how it compares](#gpui-and-egui) and what has not been tested.

> **Disclaimer:** this project was vibe-coded with an AI assistant (Claude) to scratch a personal itch:
> digitizing analog video from a USB capture card without fighting with the usual tools. It works for that
> use, on Linux and with the capture card it was developed with, but it has not been audited or tested
> broadly, and the macOS and Windows capture paths have never run on real hardware. Treat it accordingly,
> keep your original tapes until you have checked the result, and expect rough edges.

A small, focused app to capture video from a USB capture card (digitizing VHS tapes, camcorders,
consoles, any analog or HDMI source). It does one thing well: **capture while you watch, then cut the
recording into clips and export them.**

<p align="center">
  <img src="docs/images/capture.png" alt="Capture screen while recording: live picture, elapsed time and file size" width="420">
  <img src="docs/images/editor.png" alt="Editor: the video, and a timeline with three clips" width="420">
</p>

- Live video and audio preview while recording
- Record / pause / stop, with one clean file as the result, and its size shown live while it grows
- Quality profiles (High, Medium, Low) from archival to small files, or your own ffmpeg options
- Stops on its own at the end of the tape, and cuts off the blue screen
- A QuickTime-style editor: trim, split, delete, rename clips and export them
- Desktop notifications, and hooks (a command or a URL) to tell other programs
- English and Spanish interface (follows your system language by default)

Recwind is a single native binary (Rust, [GPUI](https://www.gpui.rs)) around `ffmpeg`, which
does all the heavy lifting. Recordings are deinterlaced (`yadif`), encoded as H.264 (`libx264`) and AAC, and
written as a fragmented MP4 with 1 s fragments, so a power cut loses at most a second.

## Install

The published packages are built from `main`, so they have the egui interface. To try this branch,
[build it from source](#build-from-source).

Pick one. All of them need nothing else except where noted.

| Package | For | What you need |
|---|---|---|
| **Flatpak** `Recwind-<version>-x86_64.flatpak` | Linux, any distribution | `flatpak install ./Recwind-*.flatpak`. ffmpeg is inside. Not published yet: [build it yourself](#building-the-flatpak). |
| **Tarball, bundled** `recwind-<version>-linux-x86_64-bundled.tar.gz` | Linux | Nothing: ffmpeg is inside (about 150 MB). |
| **Tarball** `recwind-<version>-linux-x86_64.tar.gz` | Linux | `ffmpeg` installed (`apt install ffmpeg`, `dnf install ffmpeg`). About 5 MB. |
| **Disk image** `Recwind-<version>-macos.dmg` | macOS | Not published yet: [build it yourself](#building-the-macos-app). |
| **Zip, bundled** `recwind-<version>-windows-x86_64-bundled.zip` | Windows | Nothing: unzip and run `recwind.exe` (ffmpeg is inside). Experimental, see [Windows](#windows). |
| **Zip** `recwind-<version>-windows-x86_64.zip` | Windows | `ffmpeg.exe` and `ffprobe.exe` in a folder called `ffmpeg` next to `recwind.exe`, or in your `PATH`. |

The Linux binaries are built on Ubuntu 22.04, so they run on any distribution with glibc 2.35 or newer
(Ubuntu 22.04+, Debian 12+, Fedora 36+). They need the ALSA library to play audio, which almost every desktop
has (`libasound2` on Debian and Ubuntu, `alsa-lib` on Fedora).

Get them from the project's Releases page. For a tarball, unpack it and run `./install.sh` to install for
your user (no root needed), or just run `./recwind` from the folder.

### macOS

Capturing on macOS (AVFoundation) and Windows (DirectShow) follows ffmpeg's documented behavior but has
**not been tested on real hardware**: the Linux path is the tested one. The editor works anywhere.

The app is not signed with an Apple Developer ID. The first time, right-click it and choose **Open**.
macOS asks for permission to use the camera and the microphone: allow both, or the capture card shows
nothing. If the disk image was built without ffmpeg, install it with `brew install ffmpeg`.

### Windows

Experimental: the DirectShow capture path has not been run on a real machine yet. Unzip the folder anywhere and
run `recwind.exe`; nothing is installed. If your capture card does not appear, run
`ffmpeg -list_devices true -f dshow -i dummy` in a command prompt and check the names Windows gives it.
Windows SmartScreen may warn about an unsigned program: choose *More info* and then *Run anyway*.

The zips are cross-compiled on Linux (`x86_64-pc-windows-gnu`, mingw-w64) by `release-windows.yml`, which is run
by hand with the tag of an existing release. To build on Windows itself: install Rust (`rustup`, the MSVC
toolchain) and the Visual Studio Build Tools with the C++ workload, then `cargo build --release`.

### Building the macOS app

The pipeline does not build the macOS app (it has no macOS runner), but you can build it on any Mac. You
need the Xcode command line tools (`xcode-select --install`), [rustup](https://rustup.rs) and ffmpeg
(`brew install ffmpeg`, which the app uses to record and export).

**For your own Mac** (the simple way; it builds for the machine you are on, so no target is needed):

```sh
cargo build --release
packaging/macos/build-app.sh 1.1.0 target/release/recwind     # -> dist/Recwind-1.1.0-macos.dmg
open dist/Recwind.app
```

**To share it** with both kinds of Mac, build a universal app (Apple Silicon and Intel). This needs the other
target installed first, and it is the step that fails with `can't find crate for core` / `the x86_64-apple-darwin
target may not be installed` if you skip it:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin
mkdir -p target/universal
lipo -create -output target/universal/recwind \
  target/aarch64-apple-darwin/release/recwind target/x86_64-apple-darwin/release/recwind
packaging/macos/build-app.sh 1.1.0 target/universal/recwind
```

`rustup target add` only works with a Rust installed by rustup. If `which cargo` points to Homebrew
(`/opt/homebrew/bin/cargo`), that Rust has no cross targets and the command does nothing useful: install
rustup (`brew install rustup`, or from rustup.rs) and make sure `~/.cargo/bin` comes first in your `PATH`.

Neither way includes ffmpeg in the app, which then uses the one from Homebrew. To bundle it, pass a folder with
static `ffmpeg` and `ffprobe` builds that include libx264 as the third argument of `build-app.sh`. The app is
not signed with a Developer ID, so the first launch needs right-click > **Open**.

### Building the Flatpak

The pipeline does not publish it yet: it needs a runner whose containers can use user namespaces. On your
own machine you need `flatpak` and `flatpak-builder` and the Flathub remote:

```sh
flatpak install flathub org.freedesktop.Platform//26.08 org.freedesktop.Sdk//26.08 \
  org.freedesktop.Sdk.Extension.rust-stable//26.08
flatpak-builder --user --install --force-clean build-dir packaging/flatpak/app.recwind.Recwind.yml
flatpak run app.recwind.Recwind
```

Use `--repo=repo` instead of `--install`, then `flatpak build-bundle repo Recwind.flatpak
app.recwind.Recwind`, to get a single file you can copy to other machines. Look at the manifest for the exact
runtime and extensions it expects; the building compiles ffmpeg with x264, so it takes a while.

## Build from source

You need a Rust toolchain ([rustup](https://rustup.rs), or `brew install rust`) and `ffmpeg` and `ffprobe` on
your `PATH`. On macOS that is all, besides the Xcode command line tools: the Metal shaders are compiled when
the app starts, so the full Xcode is not needed. On Linux you also need the development files of ALSA (audio)
and of the libraries GPUI uses:

```sh
# Debian / Ubuntu
sudo apt install build-essential pkg-config libasound2-dev libfontconfig-dev libwayland-dev \
  libx11-xcb-dev libxkbcommon-x11-dev ffmpeg
```

```sh
git switch gpui
cargo run --release                  # capture window
cargo run --release -- video.mp4     # open a video directly in the editor
```

The first build takes a while, as GPUI brings many dependencies. The release binary is about 11 MB on macOS.

### GPUI and egui

Both versions on the same Mac, playing the same 720x576 video in the editor (one short measurement, without
counting ffmpeg):

| | egui (`main`) | GPUI (this branch) |
|---|---|---|
| Memory while playing | 157 MB | 81 MB |
| CPU while playing | 13% | 19% |
| Binary | 8.9 MB | 10.6 MB |
| Building from scratch | 57 s | 107 s |

What changes when you use it:

- The text uses the font of the system.
- The dialogs to open and save files are the ones GPUI opens, which cannot filter by type of file.
- If you close the window while recording, the question also shows on the Editor tab.

Only the macOS build has been run on a desktop, and never with a real capture card. On Linux it builds and passes
the tests in CI, but nobody has opened its window there yet. Windows has not been tried. The packages (Flatpak, tarballs, Windows
zips, macOS app) have not been built from this branch.

## Capturing

1. **First run:** a settings dialog opens. Choose your capture card as the **video input**, its
   **audio input**, the **video standard** (PAL or NTSC) and the **quality** (see below). This is saved, so
   you only do it once. It can be changed later with the cog button (`Ctrl+,`).
   Pick the right entry: virtual cameras such as OBS also show up in the video list.
2. You should see the live picture straight away, and hear the audio unless you muted it with the
   speaker button.
3. **Destination.** By default each recording goes to a new file named `recwind-<date>-<time>.mp4` in
   `/var/tmp` (disk-backed; `/tmp` is often RAM and a 4-hour recording can be around 12 GB at High
   quality). In the Flatpak it is `~/Videos/Recwind`. Use
   the file button to pick your own destination, or the clock button to go back to a temporary file. The
   folder button opens the destination folder in your file manager.
4. Press **Record**. Use **Pause** and **Resume** freely, then **Stop** when you are done. Next to the clock
   you see the **size of the file** as it grows.
5. Recordings carry a **date** tag (when they started) and, if you chose the file name yourself, a **title**
   with that name. Temporary recordings have no title, since their name is just a timestamp.
6. The **maximum duration** box (default 240 min) stops the recording automatically.
7. When the **tape ends**, the recording stops on its own (see below).
8. When you stop, the film-strip button opens the recording in the editor.

| Key | Action |
|---|---|
| `R` | Record / resume |
| `P` | Pause |
| `S` | Stop |
| `Ctrl+O` | Open a video in the editor |
| `Ctrl+,` | Capture settings |

### Quality

The quality profile decides how big the recording is. The sizes are relative to High, measured by encoding a
real capture; they depend on the picture, so treat them as a guide.

| Profile | Encoding | Size |
|---|---|---|
| **High** | CRF 16, audio 192 kbps. For archiving. | 100% |
| **Medium** | CRF 20, audio 160 kbps. Very good quality. | about half |
| **Low** | CRF 24 with a light noise filter, audio 128 kbps. | about a quarter, or less |
| **Custom** | The ffmpeg encoding options you write. | |

Analog video is noisy, and noise is the most expensive thing to encode: that is why Low, which softens it a
little, is so much smaller. All the profiles use the `veryfast` preset: in the measurements a slower preset
was not smaller at the same quality, and it would use more CPU while recording. They all encode at 14 times
real time or faster.

For **Custom**, write ffmpeg output options such as `-c:v libx264 -crf 18 -preset veryfast -pix_fmt yuv420p
-c:a aac -b:a 160k`; *Start from High* fills in the High profile as a starting point. Quotes work as in a
shell. Deinterlacing is always applied, so do not use `-vf`, and the file is always a fragmented MP4 (the
app adds those flags after yours). The options are checked before they can be saved.

The same profile is offered when you export (and you can change it there). Exporting re-encodes, so a Low
export from a High recording gives you a small copy and keeps the original.

### End of the tape

When a tape ends, the VCR shows a blue (or black) screen and often rewinds on its own. Recwind watches the
picture while it records: when there has been **no picture** for a while (60 s by default), it counts as the
end of the tape. "No picture" is a flat screen of one colour (the VCR's messages written on it, such as
*STOP* or the counter, do not matter), a frozen frame, or no frames at all (signal lost).

In *Capture settings > End of the tape* you choose what happens then:

- **Stop and save** (the default): the recording stops, and the blue screen is cut off, keeping 2 s after the
  picture went so nothing of the tape is lost. The cut is made without re-encoding.
- **Only notify**: you are told, and the recording goes on.
- **Off**: the recording goes on until you stop it or it reaches its maximum duration.

While recording, a notice on the picture shows how long there has been no picture and, with *Stop and save*,
when it will stop. A short fade to black in the middle of a tape is not mistaken for the end: it has to last
the whole time set. A dark scene that is almost uniformly black for that long would be, so do not set it too
short. Snow (a VCR that switches to its tuner) is not detected yet.

### Notifications and hooks

Recwind can tell you, and other programs, what happens to a recording. Everything runs locally; nothing goes
through the cloud. In *Capture settings > Notifications*:

- **Desktop notifications**: when the tape ends, when a recording is saved, and on errors.
- **Command to run on each event**: a program, with its arguments (quotes work as in a shell; it is not run
  through a shell, so use `sh -c '...'` for pipes). It gets the event in its environment (`RECWIND_EVENT`,
  `RECWIND_FILE`, `RECWIND_TITLE`, `RECWIND_MESSAGE`) and, as JSON, on its standard input. It may run for up
  to 60 s.
- **URL to send each event to**: the JSON is POSTed to it (Home Assistant webhooks, n8n, your own server...).

*Send a test* sends a `test` event to all of them. The events are `recording_started`, `tape_ended`,
`recording_saved` and `recording_error`. Every event has `event`, `title` and `message` (in the app's
language); the others add what applies:

```json
{"event": "recording_saved", "title": "Recording saved",
 "message": "tape.mp4 (1:02:05, 245 MB)\nStopped at the end of the tape.",
 "file": "/var/tmp/tape.mp4", "bytes": 257212416, "seconds": 3725.4, "reason": "tape_end"}
```

`reason` is `user`, `time_limit`, `tape_end` or `error`; `tape_ended` has `at_seconds` (where in the
recording the picture went) and `recording_error` has `error`.

With a self-hosted [ntfy](https://ntfy.sh), the URL `http://ntfy.lan/vhs?tpl=1&t={{.title}}&m={{.message}}`
turns the JSON into a readable notification on your phone. Or, as a command:

```sh
sh -c 'curl -s -H "Title: $RECWIND_TITLE" -d "$RECWIND_MESSAGE" http://ntfy.lan/vhs'
```

In the Flatpak, the command runs inside the sandbox, so only programs in it (and in `/app`) are available;
the URL works as usual.

### How pausing works

A live device cannot be paused without losing data, so pausing closes the current segment and resuming
starts a new one (`name.part1.mp4`, `name.part2.mp4`, ...). When you stop, the segments are joined into
the final file without re-encoding (a notice is shown while it works). Each segment is trimmed to the
length of its audio first, so the joins are clean and players do not warn about timestamps. Expect a
short silent gap (about 0.1 s) at each pause.

If something goes wrong while joining, the `.partN.mp4` files are kept next to the destination.

## Editing and exporting

Open the editor from the capture window, with `Ctrl+O`, or from the command line
(`recwind video.mp4`). Your original file is never modified.

The video starts as one clip covering everything. Work on the timeline at the bottom:

- **Move:** click or drag in the timeline. Playback skips the parts you deleted, so you can preview
  the result.
- **Trim:** drag the yellow edges of the selected clip, or move the playhead and use *Start here* /
  *End here* for frame-level precision on long recordings.
- **Split:** cut the clip at the playhead.
- **Delete** the selected clip, or **keep only** the selected clip.
- **Rename:** double-click a clip. The name is shown on the clip and used when exporting.
- **Zoom:** mouse wheel over the timeline (`Shift` + wheel to scroll). Use the scrollbar when zoomed in.
- **Undo / redo** everything.

| Key | Action |
|---|---|
| `Space` | Play / pause |
| `S` | Split at the playhead |
| `Delete` / `Backspace` | Delete the selected clip |
| `I` / `O` | Selected clip starts / ends at the playhead |
| `F2` | Rename the selected clip |
| `Left` / `Right` | One frame back / forward |
| `Shift+Left` / `Shift+Right` | 5 seconds back / forward |
| `Home` / `End` | Go to the start / end |
| `Ctrl+Z` | Undo |
| `Ctrl+Shift+Z` or `Ctrl+Y` | Redo |
| `Ctrl+E` | Export |

### Export

The export dialog lists your clips with a checkbox and an editable name, so you choose which ones to
export.

<img src="docs/images/export.png" alt="Export dialog: the list of clips, the mode, the quality and the destination" width="480">

Two modes:

- **Join** the selected clips into a single video.
- **One file per clip**, named after the clip (`Wedding.mp4`). Clips without a name become
  `<source>-03.mp4`. Repeated names get a suffix, and characters that are not valid in file names are
  replaced.

If the video is a single clip with a name (one clip in the file, or one file per clip), that name is proposed
as the file name and written as the **title** tag; the **date** tag is the one of the original recording.
A joined video has no title.

Clips are always re-encoded, with the quality profile you choose in the dialog (the one from the settings
by default). The cuts are frame-exact and audio/video sync is preserved. Re-encoding is typically many
times faster than real time, so a long recording exports in minutes. There is deliberately no "copy without re-encoding" option: a stream copy can only cut
on keyframes, and the capture has one only about every 10 seconds, so the cut points would move.

## Language

The interface follows the system language (English or Spanish; anything else falls back to English).
To force one, choose it in *Capture settings > Language*. It applies immediately.

## Development

```sh
cargo test                              # unit and end-to-end tests (they use a real ffmpeg)
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo test real_device -- --ignored --nocapture   # needs the capture card and nothing else using it
```

The end-to-end tests drive the real widgets with synthetic mouse and keyboard events
(GPUI's own test support) and record from synthetic sources, so they need no
capture card or display. They skip themselves if ffmpeg is not installed.

| Module | Role |
|---|---|
| `src/capture.rs` | Capture engine: the ffmpeg process, preview frames and the audio monitor |
| `src/session.rs` | A recording without any UI: record, pause, stop, join, end of the tape, events |
| `src/capture_view.rs` | Capture screen: drives and draws the session, sends its events |
| `src/detector.rs` | Is there a picture? Tells when a tape has ended (blue screen, frozen, no frames) |
| `src/events.rs` | Recording events and where they go: desktop notifications, a command, a URL |
| `src/recorder.rs` | Joining the segments of a recording (and cutting it at the end of the tape) |
| `src/editlist.rs` | Edit model (clips, split, trim, undo), no UI |
| `src/player.rs` | Editor playback (ffmpeg in real time, clocked by the audio device) and thumbnails |
| `src/timeline.rs` | Timeline widget |
| `src/editor_view.rs` | Editor screen and export dialog |
| `src/export.rs` | ffmpeg export jobs |
| `src/devices.rs` | Capture devices and the per-platform ffmpeg input arguments |
| `src/ffmpeg.rs` | Finding ffmpeg (a bundled copy first) and reading media information |
| `src/audio.rs` | Audio output |
| `src/i18n.rs`, `src/i18n_es.rs` | Translations (strings in code are English) |
| `src/ui.rs`, `src/text_input.rs` | Shared widgets, colours and the text box |
| `src/icons.rs` | Built-in SVG icons that follow the light/dark theme |

Code, comments and commit messages are in English. To add a translatable string, wrap it in `tr("...")`
(or `trf` with `{name}` placeholders) and add its Spanish text to `src/i18n_es.rs`, keeping the table
sorted; a test fails if one is missing.

Settings are stored in `~/.config/recwind/recwind.conf` (the platform's config folder elsewhere).

To see the interface without a display, build with `--features screenshot` and run
`RECWIND_SCREENSHOT=out.png recwind` inside a headless compositor such as `cage`. The other variables that
set up the scene are described in `src/devtools.rs`. The screenshots here show a drawn, synthetic tape.

### Icon

The artwork is `packaging/icon/recwind-source.png`. After changing it, run `packaging/icon/make-icons.sh`
(needs ImageMagick 7) to regenerate the icons of every platform, and commit them. `build.rs` puts
`recwind.ico` in the Windows executable; cross-compiling needs `windres`, which comes with mingw-w64.

## Releases

Pushing a tag like `v1.0.0` runs `.forgejo/workflows/release.yml`, which builds the packages and
attaches them to a release on Forgejo. The tag must match the version in `Cargo.toml`.

- **Linux** tarballs (with and without ffmpeg) build on a normal `ubuntu-latest` runner. The architecture is
  the runner's: if you have x86_64 and ARM runners, label them so each job runs where you want.
- **Flatpak** needs a runner whose containers can use user namespaces (`flatpak-builder` runs every
  module inside bubblewrap). The job checks that first and skips itself with a warning if it cannot, so
  it costs seconds instead of failing after installing the SDK. In that case no Flatpak is attached to the
  release: [build it by hand](#building-the-flatpak).
- **macOS** is not part of the tag-triggered release: with no runner labelled `macos` the job would wait
  forever. `.forgejo/workflows/release-macos.yml` is run by hand (giving the tag) once you have such a
  runner; until then, [build it on a Mac](#building-the-macos-app). The build links Apple's frameworks, so it
  cannot be cross-compiled from Linux. To bundle ffmpeg, set the repository variables
  `FFMPEG_MACOS_ARM64_URL` and `FFMPEG_MACOS_X86_64_URL` to zip files with static `ffmpeg` and `ffprobe`
  builds that include libx264.
- A token with permission to create releases can be stored as the secret `RELEASE_TOKEN`; otherwise the
  job token is used.

The bundled ffmpeg is a GPL build (x264). Every bundled package carries its license texts and a note
(`SOURCE.txt`, made by `packaging/ci/ffmpeg-notice.sh`) saying which build it is and where its source code is.

## License

Recwind is free software, licensed under the **GNU General Public License, version 3 or (at your option)
any later version** (`GPL-3.0-or-later`). See [LICENSE](LICENSE).

- All the Rust dependencies use permissive licenses (MIT, Apache-2.0, BSD, Zlib, ISC, Unicode, CC0, CDLA) or the
  file-level MPL-2.0, which are compatible with the GPL v3.
- ffmpeg runs as a separate program and is not linked into Recwind. The bundled builds are GPL
  (`--enable-gpl --enable-libx264`) and keep their own license; their source code is available as described
  in `SOURCE.txt` next to them. The Flatpak builds ffmpeg from source.
- If you redistribute a bundled package, you take on the same duty: pass on the license texts and the
  pointer to the source code (they are already inside the package).

## Known limitations

- Capture is tested on Linux only (see [macOS](#macos)).
- The preview is 640x480 at 12 fps to keep the interface light. The recording itself is full resolution.
- There is about a second of delay at the start of each recording or resume while ffmpeg starts.
- The end of a tape is found from the picture only: a blue, black or frozen screen, or no frames. A VCR that
  shows snow when the tape ends is not detected.
- The editor shows frames from a separate ffmpeg, so scrubbing a long video takes a moment per frame.
