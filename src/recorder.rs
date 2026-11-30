//! Joining the segments of a recording into the final file.
//!
//! A live device cannot be paused, so pausing closes a segment and resuming starts a new one.

use crate::ffmpeg::{audio_duration, find_ffmpeg};
use crate::i18n::{tr, trf};
use crate::meta::Tags;
use std::path::{Path, PathBuf};
use std::process::Stdio;

pub enum Finalized {
    NothingRecorded,
    Saved,
    Failed(String),
}

/// Name of segment `n` (1-based) of `final_path`: `name.part1.mp4`.
pub fn segment_path(final_path: &Path, n: usize) -> PathBuf {
    let stem = final_path.file_stem().unwrap_or_default().to_string_lossy();
    final_path.with_file_name(format!("{stem}.part{n}.mp4"))
}

fn run_ffmpeg(args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let ff = find_ffmpeg().ok_or_else(|| tr("ffmpeg was not found in PATH").to_string())?;
    let out = crate::ffmpeg::command(ff)
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Join `segments` into `final_path` and delete them. A single segment is just renamed (it already has
/// its tags, which ffmpeg wrote while recording); a joined file gets them here.
///
/// With `keep`, only the first `keep` seconds are kept (used to drop the blue screen after a tape ended).
/// The cut is made without re-encoding, so it lands on a frame boundary just after that time.
pub fn finalize(segments: &[PathBuf], final_path: &Path, tags: &Tags, keep: Option<f64>) -> Finalized {
    let parts: Vec<&PathBuf> = segments.iter().filter(|s| std::fs::metadata(s).map(|m| m.len() > 0).unwrap_or(false)).collect();
    let keep_args: Vec<String> = keep.map(|k| vec!["-t".to_string(), format!("{:.3}", k.max(0.1))]).unwrap_or_default();
    match parts.len() {
        0 => return Finalized::NothingRecorded,
        1 if keep.is_none() => {
            return match std::fs::rename(parts[0], final_path) {
                Ok(()) => Finalized::Saved,
                Err(e) => Finalized::Failed(trf("Error saving: {err}", &[("err", e.to_string())])),
            }
        }
        1 => {
            // copied up to `keep` (ffmpeg carries the tags over); the segment stays if that fails
            let mut args: Vec<&std::ffi::OsStr> = vec!["-i".as_ref(), parts[0].as_os_str(), "-map".as_ref(), "0".as_ref()];
            args.extend([std::ffi::OsStr::new("-c"), std::ffi::OsStr::new("copy")]);
            args.extend(keep_args.iter().map(std::ffi::OsStr::new));
            args.push(final_path.as_os_str());
            return match run_ffmpeg(&args) {
                Ok(()) => {
                    let _ = std::fs::remove_file(parts[0]);
                    Finalized::Saved
                }
                Err(e) => Finalized::Failed(trf("Error saving: {err}", &[("err", e)])),
            };
        }
        _ => {}
    }

    // On stop, ffmpeg loses ~0.6 s of audio (capture buffer) but the video runs to the end. Each
    // segment except the last is trimmed to the length of its audio, with a 2-frame margin, so the
    // join has no gap and no invalid timestamps.
    let mut temp: Vec<PathBuf> = vec![];
    let mut joined: Vec<PathBuf> = vec![];
    for (i, seg) in parts.iter().enumerate() {
        let mut use_path = (*seg).clone();
        if i + 1 < parts.len() {
            if let Some(adur) = audio_duration(seg).filter(|d| *d > 0.5) {
                let stem = seg.file_stem().unwrap_or_default().to_string_lossy();
                let trimmed = seg.with_file_name(format!("{stem}.trim.mp4"));
                let t = format!("{:.3}", adur - 0.08);
                let ok = run_ffmpeg(&[
                    "-i".as_ref(),
                    seg.as_os_str(),
                    "-c".as_ref(),
                    "copy".as_ref(),
                    "-t".as_ref(),
                    t.as_ref(),
                    trimmed.as_os_str(),
                ]);
                if ok.is_ok() {
                    temp.push(trimmed.clone());
                    use_path = trimmed;
                }
            }
        }
        joined.push(use_path);
    }

    let list = PathBuf::from(format!("{}.concat.txt", final_path.display()));
    let body: String = joined.iter().map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''"))).collect();
    if let Err(e) = std::fs::write(&list, body) {
        return Finalized::Failed(trf("Error saving: {err}", &[("err", e.to_string())]));
    }
    let tag_args = tags.args();
    let mut args: Vec<&std::ffi::OsStr> =
        vec!["-f".as_ref(), "concat".as_ref(), "-safe".as_ref(), "0".as_ref(), "-i".as_ref(), list.as_os_str()];
    args.extend([std::ffi::OsStr::new("-c"), std::ffi::OsStr::new("copy")]);
    args.extend(tag_args.iter().map(std::ffi::OsStr::new));
    args.extend(keep_args.iter().map(std::ffi::OsStr::new));
    args.push(final_path.as_os_str());
    let result = run_ffmpeg(&args);
    let _ = std::fs::remove_file(&list);
    match result {
        Ok(()) => {
            for p in parts.iter().map(|p| (*p).clone()).chain(temp) {
                let _ = std::fs::remove_file(p);
            }
            Finalized::Saved
        }
        Err(e) => Finalized::Failed(trf("Error joining segments (the .partN.mp4 files are kept): {err}", &[("err", e)])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_names() {
        assert_eq!(segment_path(Path::new("/v/tape.mp4"), 2), PathBuf::from("/v/tape.part2.mp4"));
    }

    #[test]
    fn nothing_recorded() {
        assert!(matches!(
            finalize(&[PathBuf::from("/nonexistent/x.part1.mp4")], Path::new("/tmp/x.mp4"), &Tags::default(), None),
            Finalized::NothingRecorded
        ));
    }

    use crate::testutil::{need_ffmpeg, stream_duration, synth, temp_dir};

    #[test]
    fn a_single_segment_is_just_renamed() {
        need_ffmpeg!();
        let d = temp_dir("one");
        let fin = d.join("tape.mp4");
        let seg = segment_path(&fin, 1);
        synth(&seg, 4);
        assert!(matches!(finalize(std::slice::from_ref(&seg), &fin, &Tags::default(), None), Finalized::Saved));
        assert!(fin.exists() && !seg.exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn segments_are_joined_without_a_gap() {
        need_ffmpeg!();
        let d = temp_dir("two");
        let fin = d.join("tape.mp4");
        let (s1, s2) = (segment_path(&fin, 1), segment_path(&fin, 2));
        synth(&s1, 6);
        synth(&s2, 6);
        assert!(matches!(finalize(&[s1.clone(), s2.clone()], &fin, &Tags::default(), None), Finalized::Saved));
        assert!(fin.exists());
        assert!(!s1.exists() && !s2.exists(), "segments should be deleted");
        // the join must not leave a hole in the audio (the 0.08 s margin and the AAC frames cost ~0.1 s)
        let gap = crate::testutil::max_audio_gap(&fin);
        assert!(gap < 0.35, "there is a {gap:.2} s gap in the audio at the join");
        assert!(!d.join("tape.part1.trim.mp4").exists(), "temporary trims should be deleted");
        let (v, a) = (stream_duration(&fin, "v"), stream_duration(&fin, "a"));
        assert!((v - 12.0).abs() < 0.4 && (a - v).abs() < 0.3, "v={v} a={a}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_joined_file_gets_the_title_and_date() {
        need_ffmpeg!();
        let d = temp_dir("two-tags");
        let fin = d.join("tape.mp4");
        let (s1, s2) = (segment_path(&fin, 1), segment_path(&fin, 2));
        synth(&s1, 3);
        synth(&s2, 3);
        let tags = Tags::new(Some("Tape one"), Some("2026-11-21T15:30:00+01:00".into()));
        assert!(matches!(finalize(&[s1, s2], &fin, &tags, None), Finalized::Saved));
        assert_eq!(crate::ffmpeg::read_tag(&fin, "title").as_deref(), Some("Tape one"));
        assert_eq!(crate::ffmpeg::read_tag(&fin, "date").as_deref(), Some("2026-11-21T15:30:00+01:00"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn keep_cuts_a_single_segment() {
        need_ffmpeg!();
        let d = temp_dir("keep-one");
        let fin = d.join("tape.mp4");
        let seg = segment_path(&fin, 1);
        synth(&seg, 6);
        assert!(matches!(finalize(std::slice::from_ref(&seg), &fin, &Tags::default(), Some(2.5)), Finalized::Saved));
        assert!(fin.exists() && !seg.exists());
        let v = stream_duration(&fin, "v");
        assert!((v - 2.5).abs() < 0.3, "kept {v} s");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn keep_cuts_joined_segments() {
        need_ffmpeg!();
        let d = temp_dir("keep-two");
        let fin = d.join("tape.mp4");
        let (s1, s2) = (segment_path(&fin, 1), segment_path(&fin, 2));
        synth(&s1, 4);
        synth(&s2, 4);
        let tags = Tags::new(Some("Tape"), None);
        assert!(matches!(finalize(&[s1, s2], &fin, &tags, Some(6.0)), Finalized::Saved));
        let v = stream_duration(&fin, "v");
        assert!((v - 6.0).abs() < 0.3, "kept {v} s");
        assert_eq!(crate::ffmpeg::read_tag(&fin, "title").as_deref(), Some("Tape"));
        let _ = std::fs::remove_dir_all(d);
    }
}
