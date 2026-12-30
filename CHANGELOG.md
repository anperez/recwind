# Changelog

The notes of each release are taken from here, so a version needs its section before it is tagged.

## 1.2.2 - 2026-12-30

### Fixed

- Linux: no input opened with ffmpeg 9.1 or later, which includes the one in the bundled package
  (`Error opening input files: Invalid argument`).
- When the preview or a recording fails, the message says why, and not only `Invalid argument`.

## 1.2.1 - 2026-12-28

### New

- New icon: a red REC light and the rewind symbol.
- **Flatpak for Linux**, with ffmpeg inside.
- **Disk image for macOS** (Apple Silicon and Intel). It needs ffmpeg installed: `brew install ffmpeg`.
  The first time, right-click the app and choose **Open**: it is not signed with an Apple Developer ID.
- **Windows packages** with the new interface.

### Before you update

- The new interface has not been used with a real capture card yet. Make a short test recording before a long one.

## 1.2.0 - 2026-12-28

Recwind has a new interface, built with [GPUI](https://www.gpui.rs), the framework of the Zed editor. The
screens are the same ones you know, and capturing, playing and exporting work as before.

### New

- **Set the counter to 0** while recording, with the button next to the clock, like on a VCR. The recording is
  not affected, and its total time stays on screen.
- **The Editor tab opens the video you have just recorded.** If you had cuts in another video, they are still
  there when you open it again (until you quit).
- New icon for the window and for every package.

### Changed

- The interface is drawn with GPUI instead of egui, and uses the font of your system. In a short comparison on a
  Mac, playing a video took about half the memory and somewhat more CPU.
- Export, one file per clip: the destination is the folder of the file you had chosen, or the one of the
  recording if you had not chosen any.
- If you close the window while recording, the question also shows on the Editor tab.
- The dialogs to open and save files no longer filter by type of file.

### Fixed

- Opening a video from the command line with a relative path (`recwind video.mp4`) left the export folder empty.

### Before you update

- **Windows: there are no packages for this version.** Stay on 1.1.0 for now. The new interface cannot be
  cross-compiled the way the Windows packages were made.
- On Linux you need a graphics driver with Vulkan or OpenGL.
- The new interface has not been used with a real capture card yet. The capture code has not changed since 1.1.0,
  but try a short recording first.

## 1.1.0 - 2026-11-30

- The recording stops on its own at the end of the tape, and the blue screen is cut off. It can also only tell
  you, or do nothing.
- Desktop notifications when the tape ends, when a recording is saved and on errors.
- Hooks: run a command or call a URL on each event.

## 1.0.3 - 2026-11-24

- Windows: opens on machines without OpenGL 2.0, such as virtual machines and remote desktops.
- Windows: no console windows.

## 1.0.2 - 2026-11-23

- An exported file is named after the clip when there is only one, and carries title and date tags.
- macOS: asks the capture device for a frame rate it supports.
- Recwind is now licensed under the GPL, version 3 or later, and the packages include the license texts.

## 1.0.1 - 2026-11-21

- The Linux packages run on older systems (glibc 2.35 or newer).

## 1.0.0 - 2026-11-21

- First version written in Rust: capture with live preview, quality profiles, and an editor to cut and export
  clips.
