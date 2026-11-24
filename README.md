# Recwind

> **Disclaimer:** this project was vibe-coded with an AI assistant (Claude) to scratch a personal itch:
> digitizing analog video from a USB capture card without fighting with the usual tools. It works for that
> use, on Linux and with the capture card it was developed with, but it has not been audited or tested
> broadly, and the macOS and Windows capture paths have never run on real hardware. Treat it accordingly,
> keep your original tapes until you have checked the result, and expect rough edges.

A small, focused app to capture video from a USB capture card (digitizing VHS tapes, camcorders,
consoles, any analog or HDMI source). It does one thing well: **capture while you watch, then cut the
recording into clips and export them.**

- Live video and audio preview while recording
- Record / pause / stop, with one clean file as the result, and its size shown live while it grows
- Quality profiles (High, Medium, Low) from archival to small files, or your own ffmpeg options
- A QuickTime-style editor: trim, split, delete, rename clips and export them
- English and Spanish interface (follows your system language by default)

Recwind is a single native binary (Rust, [egui](https://github.com/emilk/egui)) around `ffmpeg`, which
does all the heavy lifting. Recordings are deinterlaced (`yadif`), encoded as H.264 (`libx264`) and AAC, and
written as a fragmented MP4 with 1 s fragments, so a power cut loses at most a second.

## Install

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
packaging/macos/build-app.sh 1.0.3 target/release/recwind     # -> dist/Recwind-1.0.3-macos.dmg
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
packaging/macos/build-app.sh 1.0.3 target/universal/recwind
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

You need a Rust toolchain ([rustup](https://rustup.rs)), `ffmpeg` and `ffprobe` on your `PATH`, and the
ALSA development files to link the audio:

```sh
sudo apt install libasound2-dev pkg-config ffmpeg      # Debian / Ubuntu
sudo dnf install alsa-lib-devel pkgconf ffmpeg         # Fedora (ffmpeg from RPM Fusion)
cargo run --release                  # capture window
cargo run --release -- video.mp4     # open a video directly in the editor
```

The window system (Wayland, X11) and OpenGL are loaded at run time, so no other development files are
needed. The release binary is about 12 MB.

## Capturing

1. **First run:** a settings dialog opens. Choose your capture card as the **video input**, its
   **audio input**, the **video standard** (PAL or NTSC) and the **quality** (see below). This is saved, so
   you only do it once. It can be changed later in *File > Capture settings…*.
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
7. When you stop, the film-strip button opens the recording in the editor.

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

### How pausing works

A live device cannot be paused without losing data, so pausing closes the current segment and resuming
starts a new one (`name.part1.mp4`, `name.part2.mp4`, ...). When you stop, the segments are joined into
the final file without re-encoding (a notice is shown while it works). Each segment is trimmed to the
length of its audio first, so the joins are clean and players do not warn about timestamps. Expect a
short silent gap (about 0.1 s) at each pause.

If something goes wrong while joining, the `.partN.mp4` files are kept next to the destination.

## Editing and exporting

Open the editor from the capture window, with *File > Open for editing…*, or from the command line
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
export. Two modes:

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
To force one, choose it in *File > Capture settings… > Language*. It applies immediately.

## Development

```sh
cargo test                              # unit and end-to-end tests (they use a real ffmpeg)
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo test real_device -- --ignored --nocapture   # needs the capture card and nothing else using it
```

The end-to-end tests drive the real widgets with synthetic mouse and keyboard events
([egui_kittest](https://crates.io/crates/egui_kittest)) and record from synthetic sources, so they need no
capture card or display. They skip themselves if ffmpeg is not installed.

| Module | Role |
|---|---|
| `src/capture.rs` | Capture engine: the ffmpeg process, preview frames and the audio monitor |
| `src/capture_view.rs` | Capture screen and the recording state machine |
| `src/recorder.rs` | Joining the segments of a recording |
| `src/editlist.rs` | Edit model (clips, split, trim, undo), no UI |
| `src/player.rs` | Editor playback (ffmpeg in real time, clocked by the audio device) and thumbnails |
| `src/timeline.rs` | Timeline widget |
| `src/editor_view.rs` | Editor screen and export dialog |
| `src/export.rs` | ffmpeg export jobs |
| `src/devices.rs` | Capture devices and the per-platform ffmpeg input arguments |
| `src/ffmpeg.rs` | Finding ffmpeg (a bundled copy first) and reading media information |
| `src/audio.rs` | Audio output |
| `src/i18n.rs`, `src/i18n_es.rs` | Translations (strings in code are English) |
| `src/icons.rs` | Built-in SVG icons that follow the light/dark theme |

Code, comments and commit messages are in English. To add a translatable string, wrap it in `tr("...")`
(or `trf` with `{name}` placeholders) and add its Spanish text to `src/i18n_es.rs`, keeping the table
sorted; a test fails if one is missing.

Settings are stored in `~/.config/recwind/recwind.conf` (the platform's config folder elsewhere).

To see the interface without a display, build with `--features screenshot` and run
`RECWIND_SCREENSHOT=out.png recwind` inside a headless compositor such as `cage`.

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

- All the Rust dependencies use permissive licenses (MIT, Apache-2.0, BSD, Zlib, ISC, Unicode) or the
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
- The editor shows frames from a separate ffmpeg, so scrubbing a long video takes a moment per frame.
