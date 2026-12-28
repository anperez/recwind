# Using Recwind

The details behind the [README](../README.md): how capturing, the end of the tape, hooks and exporting work.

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
8. The button next to the clock sets the **counter to 0**, like the one of a VCR, for instance to time a scene.
   It does not touch the recording: the total stays on screen, and the maximum duration still counts from the
   start.
9. When you stop, the **Editor** tab (or the film-strip button) opens the recording in the editor.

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
(`recwind video.mp4`). After a recording, the **Editor** tab goes straight to it. Your original file is never
modified. If you open another video, the cuts you had made in the first one are kept until you quit.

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

<img src="images/export.png" alt="Export dialog: the list of clips, the mode, the quality and the destination" width="480">

Two modes:

- **Join** the selected clips into a single video.
- **One file per clip**, named after the clip (`Wedding.mp4`), in the folder you choose (by default the one of
  the recording, so `/var/tmp` for the temporary ones). Clips without a name become
  `<source>-03.mp4`. Repeated names get a suffix, and characters that are not valid in file names are
  replaced.

If the video is a single clip with a name (one clip in the file, or one file per clip), that name is proposed
as the file name and written as the **title** tag; the **date** tag is the one of the original recording.
A joined video has no title.

Clips are always re-encoded, with the quality profile you choose in the dialog (the one from the settings
by default). The cuts are frame-exact and audio/video sync is preserved. Re-encoding is typically many
times faster than real time, so a long recording exports in minutes. There is deliberately no "copy without re-encoding" option: a stream copy can only cut
on keyframes, and the capture has one only about every 10 seconds, so the cut points would move.

## Language and settings

The interface follows the system language (English or Spanish; anything else falls back to English). To force
one, choose it in *Capture settings > Language*. It applies immediately.

Settings are stored in `~/.config/recwind/recwind.conf` (the platform's config folder elsewhere).
