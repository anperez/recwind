# Developing Recwind

To build and run it, see [Build from source](../README.md#build-from-source).

## Tests and code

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

To see the interface without a display, build with `--features screenshot` and run
`RECWIND_SCREENSHOT=out.png recwind` inside a headless compositor such as `cage`. The other variables that
set up the scene are described in `src/devtools.rs`. The screenshots here show a drawn, synthetic tape.

## Icon

The artwork is `packaging/icon/recwind-source.png`. After changing it, run `packaging/icon/make-icons.sh`
(needs ImageMagick 7) to regenerate the icons of every platform, and commit them. `build.rs` puts
`recwind.ico` in the Windows executable; cross-compiling needs `windres`, which comes with mingw-w64.

## Building the macOS app

The disk image of each release is built by the pipeline, but you can also build it on any Mac. You
need the Xcode command line tools (`xcode-select --install`), [rustup](https://rustup.rs) and ffmpeg
(`brew install ffmpeg`, which the app uses to record and export).

**For your own Mac** (the simple way; it builds for the machine you are on, so no target is needed):

```sh
cargo build --release
packaging/macos/build-app.sh 1.2.2 target/release/recwind     # -> dist/Recwind-1.2.2-macos.dmg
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
packaging/macos/build-app.sh 1.2.2 target/universal/recwind
```

`rustup target add` only works with a Rust installed by rustup. If `which cargo` points to Homebrew
(`/opt/homebrew/bin/cargo`), that Rust has no cross targets and the command does nothing useful: install
rustup (`brew install rustup`, or from rustup.rs) and make sure `~/.cargo/bin` comes first in your `PATH`.

Neither way includes ffmpeg in the app, which then uses the one from Homebrew. To bundle it, pass a folder with
static `ffmpeg` and `ffprobe` builds that include libx264 as the third argument of `build-app.sh`. The app is
not signed with a Developer ID, so the first launch needs right-click > **Open**.

## Building the Flatpak

The pipeline builds it for each release. To do it on your own machine you need `flatpak` and `flatpak-builder` and the Flathub remote:

```sh
# The list of crates, which is not in the repository (needs the Python packages aiohttp and tomlkit)
curl -fsSLO https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/master/cargo/flatpak-cargo-generator.py
python3 flatpak-cargo-generator.py Cargo.lock -o packaging/flatpak/cargo-sources.json

flatpak install flathub org.freedesktop.Platform//26.08 org.freedesktop.Sdk//26.08 \
  org.freedesktop.Sdk.Extension.rust-stable//26.08
flatpak-builder --user --install --force-clean build-dir packaging/flatpak/app.recwind.Recwind.yml
flatpak run app.recwind.Recwind
```

Use `--repo=repo` instead of `--install`, then `flatpak build-bundle repo Recwind.flatpak
app.recwind.Recwind`, to get a single file you can copy to other machines. Look at the manifest for the exact
runtime and extensions it expects; the building compiles ffmpeg with x264, so it takes a while.

## Building on Windows

The pipeline builds the program on Windows for each release, because GPUI compiles its shaders with `fxc.exe`,
from the Windows SDK. To do it yourself, install Rust (`rustup`, the MSVC toolchain) and the Visual Studio Build
Tools with the C++ workload, then run `cargo build --release`. Put `ffmpeg.exe` and `ffprobe.exe` in a folder called
`ffmpeg` next to `recwind.exe`, or in your `PATH`.

If your capture card does not appear, run `ffmpeg -list_devices true -f dshow -i dummy` in a command prompt and
check the names Windows gives it.

## Releases

Pushing a tag like `v1.0.0` runs `.forgejo/workflows/release.yml`, which builds the packages and
attaches them to a release on Forgejo. The tag must match the version in `Cargo.toml`, and
[CHANGELOG.md](../CHANGELOG.md) must have a section for that version: it becomes the notes of the release.

The same workflow can be run by hand (*Actions > release > Run workflow*) with the tag of an existing release, to
build its packages again. Each job needs a runner with its label:

- **Linux** tarballs (with and without ffmpeg): `ubuntu-latest`. The architecture is the runner's.
- **Flatpak**: `flatpak`, a runner that starts privileged containers (`privileged: true` in the `container`
  section of its configuration), because `flatpak-builder` runs every module inside bubblewrap.
- **macOS**: `macos`, a Mac that runs the jobs directly (label `macos:host`), with node and the Xcode command line
  tools. To bundle ffmpeg, set the repository variables `FFMPEG_MACOS_ARM64_URL` and `FFMPEG_MACOS_X86_64_URL` to
  zip files with static `ffmpeg` and `ffprobe` builds that include libx264.
- **Windows**: `windows`, a Windows machine that runs the jobs directly (label `windows:host`), with git, node, rustup
  and the Visual Studio Build Tools.
- A token with permission to create releases can be stored as the secret `RELEASE_TOKEN`; otherwise the
  job token is used.

On GitHub, `.github/workflows` does the same with GitHub's own runners: `ci.yml` checks the pushes to `main` and the
pull requests, and `release.yml` builds the packages of a tag and publishes them once they are all ready. It needs no
secrets. Forgejo ignores that directory while `.forgejo/workflows` exists. The GitHub repository is a mirror that is
overwritten on every push, so pull requests are not merged there: their commits are brought to the Forgejo repository.

The bundled ffmpeg is a GPL build (x264). Every bundled package carries its license texts and a note
(`SOURCE.txt`, made by `packaging/ci/ffmpeg-notice.sh`) saying which build it is and where its source code is.

## Licenses of the packages

- All the Rust dependencies use permissive licenses (MIT, Apache-2.0, BSD, Zlib, ISC, Unicode, CC0, CDLA) or the
  file-level MPL-2.0, which are compatible with the GPL v3.
- ffmpeg runs as a separate program and is not linked into Recwind. The bundled builds are GPL
  (`--enable-gpl --enable-libx264`) and keep their own license; their source code is available as described
  in `SOURCE.txt` next to them. The Flatpak builds ffmpeg from source.
- If you redistribute a bundled package, you take on the same duty: pass on the license texts and the
  pointer to the source code (they are already inside the package).
