# Recwind

A small, focused app to digitize analog video (VHS tapes and the like) through a USB capture card.
It does one thing well: **capture a tape while you watch it, then cut it into clips and export them.**

- Live video and audio preview while recording
- Record / pause / stop, with one clean file as the result
- A QuickTime-style editor: trim, split, delete, rename clips and export them
- English and Spanish interface (follows your system language by default)

Recwind is a single native binary (Rust, [egui](https://github.com/emilk/egui)) around `ffmpeg`, which
does all the heavy lifting. The capture parameters are the ones from [`vcr-recorder.sh`](vcr-recorder.sh):
PAL, `yadif` deinterlacing, H.264 (`libx264`, CRF 16), AAC 192k and fragmented MP4, so a power cut does
not destroy the recording.

## Install

Pick one. All of them need nothing else except where noted.

| Package | For | What you need |
|---|---|---|
| **Flatpak** `Recwind-<version>-x86_64.flatpak` | Linux, any distribution | `flatpak install ./Recwind-*.flatpak`. ffmpeg is inside. |
| **Tarball, bundled** `recwind-<version>-linux-x86_64-bundled.tar.gz` | Linux | Nothing: ffmpeg is inside (about 150 MB). |
| **Tarball** `recwind-<version>-linux-x86_64.tar.gz` | Linux | `ffmpeg` installed (`apt install ffmpeg`, `dnf install ffmpeg`). About 5 MB. |
| **Disk image** `Recwind-<version>-macos.dmg` | macOS | See [macOS](#macos). |

Get them from the project's Releases page. For a tarball, unpack it and run `./install.sh` to install for
your user (no root needed), or just run `./recwind` from the folder.

### macOS

Capturing on macOS (AVFoundation) and Windows (DirectShow) follows ffmpeg's documented behavior but has
**not been tested on real hardware**: the Linux path is the tested one. The editor works anywhere.

The app is not signed with an Apple Developer ID. The first time, right-click it and choose **Open**.
macOS asks for permission to use the camera and the microphone: allow both, or the capture card shows
nothing. If the disk image was built without ffmpeg, install it with `brew install ffmpeg`.

## Build from source

You need a Rust toolchain ([rustup](https://rustup.rs)), `ffmpeg` and `ffprobe` on your `PATH`, and the
ALSA development files to link the audio:

```sh
sudo apt install libasound2-dev pkg-config ffmpeg      # Debian / Ubuntu
sudo dnf install alsa-lib-devel pkgconf ffmpeg         # Fedora (ffmpeg from RPM Fusion)
cargo run --release                  # capture window
cargo run --release -- tape.mp4      # open a video directly in the editor
```

The window system (Wayland, X11) and OpenGL are loaded at run time, so no other development files are
needed. The release binary is about 12 MB.

## Capturing a tape

1. **First run:** a settings dialog opens. Choose your capture card as the **video input**, its
   **audio input**, and the **tape standard** (PAL or NTSC). This is saved, so you only do it once. It
   can be changed later in *File > Capture settings…*.
   Pick the right entry: virtual cameras such as OBS also show up in the video list.
2. You should see the live picture straight away, and hear the audio unless you muted it with the
   speaker button.
3. **Destination.** By default each recording goes to a new temporary file in `/var/tmp` (disk-backed;
   `/tmp` is often RAM and a 4-hour tape is around 12 GB). In the Flatpak it is `~/Videos/Recwind`. Use
   the file button to pick your own destination, or the clock button to go back to a temporary file. The
   folder button opens the destination folder in your file manager.
4. Press **Record**. Use **Pause** and **Resume** freely, then **Stop** when the tape is done.
5. The **maximum duration** box (default 240 min) stops the recording automatically.
6. When you stop, the film-strip button opens the recording in the editor.

| Key | Action |
|---|---|
| `R` | Record / resume |
| `P` | Pause |
| `S` | Stop |
| `Ctrl+O` | Open a video in the editor |
| `Ctrl+,` | Capture settings |

### How pausing works

A live device cannot be paused without losing data, so pausing closes the current segment and resuming
starts a new one (`name.part1.mp4`, `name.part2.mp4`, ...). When you stop, the segments are joined into
the final file without re-encoding (a notice is shown while it works). Each segment is trimmed to the
length of its audio first, so the joins are clean and players do not warn about timestamps. Expect a
short silent gap (about 0.1 s) at each pause.

If something goes wrong while joining, the `.partN.mp4` files are kept next to the destination.

## Editing and exporting

Open the editor from the capture window, with *File > Open for editing…*, or from the command line
(`recwind tape.mp4`). Your original file is never modified.

The video starts as one clip covering everything. Work on the timeline at the bottom:

- **Move:** click or drag in the timeline. Playback skips the parts you deleted, so you can preview
  the result.
- **Trim:** drag the yellow edges of the selected clip, or move the playhead and use *Start here* /
  *End here* for frame-level precision on long tapes.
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

Clips are always re-encoded, with the same quality as the capture (CRF 16). The cuts are frame-exact and
audio/video sync is preserved. Re-encoding is typically many times faster than real time, so a long tape
exports in minutes. There is deliberately no "copy without re-encoding" option: a stream copy can only cut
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

Pushing a tag like `v0.1.0` runs `.forgejo/workflows/release.yml`, which builds the packages and
attaches them to a release on Forgejo. The tag must match the version in `Cargo.toml`.

- **Linux** tarballs (with and without ffmpeg) build on a normal `ubuntu-latest` runner.
- **Flatpak** needs a runner that allows privileged containers; if it does not, the job fails and is
  ignored. You can build it by hand with `packaging/flatpak/app.recwind.Recwind.yml`.
- **macOS** needs a macOS runner (label `macos`): the build links Apple's frameworks, which only exist
  in the macOS SDK, so it cannot be cross-compiled from Linux. To bundle ffmpeg, set the repository
  variables `FFMPEG_MACOS_ARM64_URL` and `FFMPEG_MACOS_X86_64_URL` to zip files with static `ffmpeg` and
  `ffprobe` builds that include libx264.
- A token with permission to create releases can be stored as the secret `RELEASE_TOKEN`; otherwise the
  job token is used.

The bundled ffmpeg is a GPL build (x264). Keep that in mind if you redistribute the bundled packages.

## Known limitations

- Capture is tested on Linux only (see [macOS](#macos)).
- The preview is 640x480 at 12 fps to keep the interface light. The recording itself is full resolution.
- There is about a second of delay at the start of each recording or resume while ffmpeg starts.
- The editor shows frames from a separate ffmpeg, so scrubbing a long video takes a moment per frame.
