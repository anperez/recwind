# Recwind

A small, focused app to digitize analog video (VHS tapes and the like) through a USB capture card.
It does one thing well: **capture a tape while you watch it, then cut it into clips and export them.**

- Live video and audio preview while recording
- Record / pause / stop, with one clean file as the result
- A QuickTime-style editor: trim, split, delete, rename clips and export them
- English and Spanish interface (follows your system language by default)

Recwind is a thin GUI (PySide6 / Qt 6) around `ffmpeg`, which does all the heavy lifting. The capture
parameters are the ones from [`vcr-recorder.sh`](vcr-recorder.sh): PAL, `yadif` deinterlacing, H.264
(`libx264`, CRF 16), AAC 192k and fragmented MP4, so a power cut does not destroy the recording.

## Requirements

| | |
|---|---|
| Python | 3.10 or newer |
| Python packages | `PySide6` (see `requirements.txt`) |
| System | `ffmpeg` and `ffprobe` in your `PATH` |
| Capture | **Linux only for now** (V4L2 video + PulseAudio/PipeWire audio) |

The editor (opening, cutting and exporting an existing video) only needs Python, PySide6 and `ffmpeg`,
so it should work on any platform. Capturing on macOS and Windows is not implemented yet.

## Install

```sh
git clone ssh://git@git.i.0xa1.com:2222/0xa1/recwind.git
cd recwind
python3 -m venv .venv
. .venv/bin/activate
pip install -r requirements.txt
```

## Run

```sh
python3 -m recwind                # capture window
python3 -m recwind tape.mp4       # open a video directly in the editor
```

## Capturing a tape

1. **First run:** a settings dialog opens. Choose your capture card as the **video input**, its
   **audio input**, and the **tape standard** (PAL or NTSC). This is saved, so you only do it once. It
   can be changed later in *File ▸ Capture settings…*.
   Pick the right entry: virtual cameras such as OBS also show up in the video list.
2. You should see the live picture straight away, and hear the audio unless you muted it with the
   speaker button.
3. **Destination.** By default each recording goes to a new temporary file in `/var/tmp` (disk-backed;
   `/tmp` is often RAM and a 4-hour tape is around 12 GB). Use the file button to pick your own
   destination, or the clock button to go back to a temporary file. The folder button opens the
   destination folder in your file manager.
4. Press **Record**. Use **Pause** and **Resume** freely, then **Stop** when the tape is done.
5. The **maximum duration** box (default 240 min) stops the recording automatically.
6. When you stop, the film-strip button opens the recording in the editor.

| Key | Action |
|---|---|
| `R` | Record / resume |
| `P` | Pause |
| `S` | Stop |
| `Ctrl+O` | Open a video in the editor |

### How pausing works

A live device cannot be paused without losing data, so pausing closes the current segment and resuming
starts a new one (`name.part1.mp4`, `name.part2.mp4`, ...). When you stop, the segments are joined into
the final file without re-encoding. Each segment is trimmed to the length of its audio first, so the
joins are clean and players do not warn about timestamps. Expect a short silent gap (about 0.1 s) at
each pause.

If something goes wrong while joining, the `.partN.mp4` files are kept next to the destination.

## Editing and exporting

Open the editor from the capture window, with *File ▸ Open for editing…*, or from the command line
(`python3 -m recwind tape.mp4`). Your original file is never modified.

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
To force one, choose it in *File ▸ Capture settings… ▸ Language*. It applies immediately.

## Development

```sh
python3 tests/test_editlist.py   # edit model
python3 tests/test_i18n.py       # every string has a Spanish translation
```

| Module | Role |
|---|---|
| `recwind/engine.py` | Capture engine: the ffmpeg process, preview and audio monitor |
| `recwind/window.py` | Capture window and recording state machine |
| `recwind/editlist.py` | Edit model (clips, split, trim, undo), no Qt |
| `recwind/timeline.py` | Timeline widget and thumbnails |
| `recwind/editor.py` | Editor window and export dialog |
| `recwind/export.py` | ffmpeg export jobs |
| `recwind/i18n.py`, `i18n_es.py` | Translations (strings in code are English) |
| `recwind/icons.py` | Built-in SVG icons that follow the light/dark theme |

Code, comments and commit messages are in English. To add a translatable string, wrap it in `tr("...")`
and add its Spanish text to `recwind/i18n_es.py`; the i18n test fails if one is missing.

Settings are stored with Qt's `QSettings` (on Linux, `~/.config/recwind/recwind.conf`). Settings from
the earlier `videocap` name are copied over automatically on first run.

## Known limitations

- Capture is implemented for Linux only. The platform-specific input arguments live in `input_args()`
  in `recwind/engine.py`; macOS (`avfoundation`) and Windows (`dshow`) would be added there.
- The preview is 640x480 at 12 fps to keep the interface light. The recording itself is full resolution.
- There is about a second of delay at the start of each recording or resume while ffmpeg starts.
