<p align="center"><img src="packaging/icon/recwind-256.png" alt="Recwind icon: a red REC light and the rewind symbol" width="128"></p>

<h1 align="center">Recwind</h1>

<p align="center">Digitize VHS tapes, camcorders and any other analog video from a USB capture card:<br>
capture while you watch, then cut the recording into clips and export them.</p>

<p align="center">
  <img src="docs/images/capture.png" alt="Capture screen while recording: live picture, elapsed time and file size" width="420">
  <img src="docs/images/editor.png" alt="Editor: the video, and a timeline with three clips" width="420">
</p>

> **Disclaimer:** this project was vibe-coded with an AI assistant (Claude) to scratch a personal itch:
> digitizing analog video from a USB capture card without fighting with the usual tools.

## Features

- Live video and audio preview while recording, with pause and resume
- Stops on its own at the end of the tape, and cuts off the blue screen
- Quality profiles from archival to small files, or your own ffmpeg options
- Editor to trim, split, rename and export clips
- Desktop notifications, and hooks to run a command or call a URL
- English and Spanish

## Install

Download it from the [Releases](https://git.i.0xa1.com/0xa1/recwind/releases) page:

| System | File | Notes |
|---|---|---|
| Linux | `.flatpak` | `flatpak install ./Recwind-*.flatpak` |
| Linux | `-linux-x86_64-bundled.tar.gz` | Unpack and run `./install.sh`. ffmpeg is inside. |
| Linux | `-linux-x86_64.tar.gz` | The same, but it uses the `ffmpeg` of your system. |
| macOS | `.dmg` | Needs `brew install ffmpeg`. Not signed: the first time, right-click the app and choose **Open**. |
| Windows | `-windows-x86_64-bundled.zip` | Unzip and run `recwind.exe`. ffmpeg is inside. Not signed: if SmartScreen warns, choose *More info* and *Run anyway*. |

The tarballs need glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36).

## Usage

1. Choose your capture card, its audio input, PAL or NTSC, and the quality. It only asks the first time.
2. Press **Record**, and play the tape. The recording stops when the tape ends, or when you press **Stop**.
3. Go to the **Editor** tab, cut the video into clips, and export them.

Recordings are saved in `/var/tmp` (`~/Videos/Recwind` in the Flatpak) unless you choose another file. To edit
a video you already have, run `recwind video.mp4`.

The [user guide](docs/usage.md) has the keyboard shortcuts, the quality profiles, the hooks and the rest of the
details.

## Build from source

You need [Rust](https://rustup.rs) and `ffmpeg`. On macOS, also the Xcode command line tools. On Debian or
Ubuntu, also these libraries:

```sh
sudo apt install build-essential pkg-config libasound2-dev libfontconfig-dev libwayland-dev \
  libx11-xcb-dev libxkbcommon-x11-dev
```

```sh
cargo run --release
```

Recwind is written in Rust with [GPUI](https://www.gpui.rs), and uses `ffmpeg` to capture and encode. The
[development guide](docs/development.md) covers the tests, the code layout, the packages and the releases.

## Known limitations

- Capturing has only been tested with real hardware on Linux.
- A tape that ends in snow, instead of a blue or black screen, does not stop the recording.
- If the window stays black on a Linux machine without a graphics card, start it with
  `VK_ICD_FILENAMES=/none recwind`.

## License

[GPL-3.0-or-later](LICENSE). The packages that include ffmpeg carry its license and a link to its source code.
