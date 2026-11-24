//! Export with ffmpeg from a list of clips. Always re-encoded: a stream copy can only cut on
//! keyframes, which are about 10 s apart in a capture, so the cut points would move.

use crate::ffmpeg::find_ffmpeg;
use crate::i18n::{tr, trf};
use crate::meta::Tags;
use crate::quality::Encoding;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct Job {
    /// ffmpeg arguments (without the program name and without `-progress`)
    pub args: Vec<String>,
    /// duration of the output, used to compute progress
    pub seconds: f64,
    pub out: PathBuf,
}

fn s(x: impl AsRef<str>) -> String {
    x.as_ref().to_string()
}

/// One video with all the clips, re-encoded: exact cuts.
pub fn joined_job(src: &Path, clips: &[(f64, f64)], out: &Path, enc: &Encoding) -> Job {
    let mut parts = vec![];
    let mut labels = String::new();
    for (i, (a, b)) in clips.iter().enumerate() {
        // Subtract the SAME start from video and audio (not PTS-STARTPTS, which zeroes each stream
        // separately): in the captures the video starts ~0.08 s after the audio, and this keeps that.
        parts.push(format!("[0:v]trim=start={a:.3}:end={b:.3},setpts=PTS-{a:.3}/TB[v{i}]"));
        parts.push(format!("[0:a]atrim=start={a:.3}:end={b:.3},asetpts=PTS-{a:.3}/TB[a{i}]"));
        labels += &format!("[v{i}][a{i}]");
    }
    let mut graph = format!("{};{labels}concat=n={}:v=1:a=1[v][a]", parts.join(";"), clips.len());
    // the profile's video filter (the noise reduction of "Low") goes after the join
    let video = match &enc.filter {
        Some(f) => {
            graph += &format!(";[v]{f}[vf]");
            "[vf]"
        }
        None => "[v]",
    };
    let mut args = vec![s("-i"), s(src.to_string_lossy()), s("-filter_complex"), graph, s("-map"), s(video), s("-map"), s("[a]")];
    args.extend(enc.args.iter().cloned());
    args.extend([s("-movflags"), s("+faststart"), s(out.to_string_lossy())]);
    Job { args, seconds: clips.iter().map(|(a, b)| b - a).sum(), out: out.to_path_buf() }
}

/// A single clip, re-encoded.
pub fn clip_job(src: &Path, start: f64, end: f64, out: &Path, enc: &Encoding) -> Job {
    let mut args = vec![s("-ss"), format!("{start:.3}"), s("-to"), format!("{end:.3}"), s("-i"), s(src.to_string_lossy())];
    if let Some(f) = &enc.filter {
        args.extend([s("-vf"), f.clone()]);
    }
    args.extend(enc.args.iter().cloned());
    args.extend([s("-movflags"), s("+faststart"), s(out.to_string_lossy())]);
    Job { args, seconds: end - start, out: out.to_path_buf() }
}

impl Job {
    /// Write the title and date into the output (the options go just before the output file).
    pub fn tagged(mut self, tags: &Tags) -> Job {
        let at = self.args.len() - 1;
        self.args.splice(at..at, tags.args());
        self
    }
}

/// Replace characters that are not valid in file names.
pub fn safe_filename(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if "\\/:*?\"<>|".contains(c) || (c as u32) < 32 { '_' } else { c }).collect();
    cleaned.trim_matches(|c| c == ' ' || c == '.').to_string()
}

/// Output files for "one file per clip": the clip name, or `<source>-NN` if it has none.
/// Repeated names get a numeric suffix. `items` is (clip index, custom name or "").
pub fn unique_outputs(folder: &Path, stem: &str, items: &[(usize, String)]) -> Vec<PathBuf> {
    let mut used: Vec<String> = vec![];
    let mut outs = vec![];
    for (i, custom) in items {
        let mut base = safe_filename(custom);
        if base.is_empty() {
            base = format!("{stem}-{:02}", i + 1);
        }
        let mut cand = base.clone();
        let mut n = 2;
        while used.contains(&cand.to_lowercase()) {
            cand = format!("{base}-{n}");
            n += 1;
        }
        used.push(cand.to_lowercase());
        outs.push(folder.join(format!("{cand}.mp4")));
    }
    outs
}

// ------------------------------------------------------------------------------------------ runner

#[derive(Default)]
struct State {
    progress: f32,
    result: Option<Result<String, String>>,
}

/// A running export. Poll `progress()` / `result()` from the UI; `cancel()` stops it.
pub struct ExportHandle {
    state: Arc<Mutex<State>>,
    cancel: Arc<AtomicBool>,
}

impl ExportHandle {
    /// Dev only: a handle that never finishes, stuck at `progress`, to look at the progress dialog.
    #[cfg(feature = "screenshot")]
    pub fn fake(progress: f32) -> ExportHandle {
        ExportHandle { state: Arc::new(Mutex::new(State { progress, result: None })), cancel: Arc::new(AtomicBool::new(false)) }
    }

    pub fn progress(&self) -> f32 {
        self.state.lock().unwrap().progress
    }
    /// `Some` once finished: Ok(message) or Err(message).
    pub fn result(&self) -> Option<Result<String, String>> {
        self.state.lock().unwrap().result.clone()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Run the jobs one after another on a background thread.
pub fn start(jobs: Vec<Job>, repaint: Arc<dyn Fn() + Send + Sync>) -> ExportHandle {
    let state = Arc::new(Mutex::new(State::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let handle = ExportHandle { state: state.clone(), cancel: cancel.clone() };
    std::thread::spawn(move || {
        let result = run_jobs(&jobs, &state, &cancel, &repaint);
        if result.is_err() {
            for j in &jobs {
                let _ = std::fs::remove_file(&j.out); // never leave half-written files
            }
        }
        state.lock().unwrap().result = Some(result);
        repaint();
    });
    handle
}

fn run_jobs(
    jobs: &[Job],
    state: &Arc<Mutex<State>>,
    cancel: &Arc<AtomicBool>,
    repaint: &Arc<dyn Fn() + Send + Sync>,
) -> Result<String, String> {
    let ffmpeg = find_ffmpeg().ok_or_else(|| tr("ffmpeg was not found in PATH").to_string())?;
    let total: f64 = jobs.iter().map(|j| j.seconds).sum::<f64>().max(0.001);
    let mut done = 0.0;
    for job in jobs {
        let mut child = crate::ffmpeg::command(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostats", "-y", "-stats_period", "0.1", "-progress", "pipe:1"])
            .args(&job.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut stderr = child.stderr.take().unwrap();
        let err_thread = std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = stderr.read_to_string(&mut buf);
            buf
        });
        let stdout = child.stdout.take().unwrap();
        // Cancelling kills the process, which closes the pipe and ends this loop.
        let killer = {
            let cancel = cancel.clone();
            let pid_child = Arc::new(Mutex::new(Some(child)));
            let watcher = pid_child.clone();
            let handle = std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let mut guard = watcher.lock().unwrap();
                match guard.as_mut() {
                    None => return,
                    Some(c) => {
                        if cancel.load(Ordering::Relaxed) {
                            let _ = c.kill();
                            return;
                        }
                        if matches!(c.try_wait(), Ok(Some(_))) {
                            return;
                        }
                    }
                }
            });
            (pid_child, handle)
        };
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(v) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = v.trim().parse::<i64>() {
                    let cur = (us as f64 / 1e6).clamp(0.0, job.seconds);
                    state.lock().unwrap().progress = ((done + cur) / total).min(1.0) as f32;
                    repaint();
                }
            }
        }
        let status = killer.0.lock().unwrap().take().map(|mut c| c.wait());
        let _ = killer.1.join();
        let err = err_thread.join().unwrap_or_default();
        if cancel.load(Ordering::Relaxed) {
            return Err(tr("Export cancelled").to_string());
        }
        match status {
            Some(Ok(st)) if st.success() => {}
            Some(Ok(st)) => {
                let msg = err.trim().to_string();
                return Err(if msg.is_empty() {
                    trf("ffmpeg exited with code {code}", &[("code", st.code().unwrap_or(-1).to_string())])
                } else {
                    msg
                });
            }
            _ => return Err(err.trim().to_string()),
        }
        done += job.seconds;
    }
    state.lock().unwrap().progress = 1.0;
    let names: Vec<String> = jobs.iter().map(|j| j.out.file_name().unwrap_or_default().to_string_lossy().to_string()).collect();
    Ok(trf("Exported: {files}", &[("files", names.join(", "))]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joined_graph_matches_the_python_version() {
        let j = joined_job(Path::new("/in.mp4"), &[(0.0, 20.0), (40.0, 60.0)], Path::new("/out.mp4"), &Encoding::default());
        let graph = &j.args[j.args.iter().position(|a| a == "-filter_complex").unwrap() + 1];
        assert_eq!(
            graph,
            "[0:v]trim=start=0.000:end=20.000,setpts=PTS-0.000/TB[v0];[0:a]atrim=start=0.000:end=20.000,asetpts=PTS-0.000/TB[a0];\
             [0:v]trim=start=40.000:end=60.000,setpts=PTS-40.000/TB[v1];[0:a]atrim=start=40.000:end=60.000,asetpts=PTS-40.000/TB[a1];\
             [v0][a0][v1][a1]concat=n=2:v=1:a=1[v][a]"
        );
        assert_eq!(j.seconds, 40.0);
    }

    #[test]
    fn the_profiles_reach_the_ffmpeg_arguments() {
        use crate::quality::Quality;
        let low = Encoding::for_profile(Quality::Low);
        let med = Encoding::for_profile(Quality::Medium);
        // a clip: the noise filter becomes -vf, and the codec options follow
        let j = clip_job(Path::new("/in.mp4"), 1.0, 5.0, Path::new("/o.mp4"), &low);
        let a = j.args.join(" ");
        assert!(a.contains("-vf hqdn3d=2:1.5:3:3 -c:v libx264 -crf 24"), "{a}");
        assert!(a.ends_with("-movflags +faststart /o.mp4"), "{a}");
        assert!(!clip_job(Path::new("/in.mp4"), 1.0, 5.0, Path::new("/o.mp4"), &med).args.contains(&"-vf".to_string()));
        // a join: the filter goes after the concat, and that is what gets mapped
        let j = joined_job(Path::new("/in.mp4"), &[(0.0, 2.0), (4.0, 6.0)], Path::new("/o.mp4"), &low);
        let a = j.args.join(" ");
        assert!(a.contains("concat=n=2:v=1:a=1[v][a];[v]hqdn3d=2:1.5:3:3[vf]"), "{a}");
        assert!(a.contains("-map [vf] -map [a] -c:v libx264 -crf 24"), "{a}");
        let a = joined_job(Path::new("/in.mp4"), &[(0.0, 2.0), (4.0, 6.0)], Path::new("/o.mp4"), &med).args.join(" ");
        assert!(a.contains("-map [v] -map [a] -c:v libx264 -crf 20"), "{a}");
    }

    #[test]
    fn file_names() {
        assert_eq!(safe_filename("a/b:c*\"?"), "a_b_c___");
        assert_eq!(safe_filename("  .name. "), "name");
        let outs = unique_outputs(
            Path::new("/o"),
            "src",
            &[(0, "Wedding".into()), (1, "Wedding".into()), (2, "".into()), (3, "wedding".into())],
        );
        let names: Vec<_> = outs.iter().map(|p| p.file_name().unwrap().to_str().unwrap().to_string()).collect();
        assert_eq!(names, ["Wedding.mp4", "Wedding-2.mp4", "src-03.mp4", "wedding-3.mp4"]);
    }

    // ---- tests with a real ffmpeg

    use crate::testutil::{need_ffmpeg, stream_duration, synth, temp_dir};

    fn wait(h: &ExportHandle) -> Result<String, String> {
        for _ in 0..3000 {
            if let Some(r) = h.result() {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        panic!("export did not finish");
    }

    fn noop() -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(|| {})
    }

    #[test]
    fn exports_one_clip_with_exact_length() {
        need_ffmpeg!();
        let d = temp_dir("clip");
        let src = d.join("src.mp4");
        synth(&src, 20);
        let out = d.join("clip.mp4");
        let h = start(vec![clip_job(&src, 5.0, 9.0, &out, &Encoding::default())], noop());
        assert!(wait(&h).is_ok());
        assert!((stream_duration(&out, "v") - 4.0).abs() < 0.1);
        assert!((stream_duration(&out, "a") - 4.0).abs() < 0.1);
        assert_eq!(h.progress(), 1.0);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn joins_clips_keeping_audio_and_video_aligned() {
        need_ffmpeg!();
        let d = temp_dir("join");
        let src = d.join("src.mp4");
        synth(&src, 20);
        let out = d.join("joined.mp4");
        let h = start(vec![joined_job(&src, &[(0.0, 5.0), (10.0, 15.0)], &out, &Encoding::default())], noop());
        assert!(wait(&h).is_ok());
        let (v, a) = (stream_duration(&out, "v"), stream_duration(&out, "a"));
        assert!((v - 10.0).abs() < 0.3 && (a - v).abs() < 0.15, "v={v} a={a}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn cancelling_removes_the_partial_file() {
        need_ffmpeg!();
        let d = temp_dir("cancel");
        let src = d.join("src.mp4");
        synth(&src, 30);
        let out = d.join("never.mp4");
        let h = start(vec![clip_job(&src, 0.0, 30.0, &out, &Encoding::default())], noop());
        std::thread::sleep(std::time::Duration::from_millis(150));
        h.cancel();
        let r = wait(&h);
        assert!(r.is_err(), "{r:?}");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!out.exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn an_ffmpeg_error_is_reported() {
        need_ffmpeg!();
        let d = temp_dir("err");
        let h = start(vec![clip_job(&d.join("missing.mp4"), 0.0, 1.0, &d.join("o.mp4"), &Encoding::default())], noop());
        let r = wait(&h);
        assert!(r.is_err() && !r.unwrap_err().is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    /// How smoothly the progress arrives: the UI can only draw what it is told.
    #[test]
    fn progress_arrives_in_many_small_steps() {
        need_ffmpeg!();
        let d = temp_dir("steps");
        let src = d.join("src.mp4");
        // long enough to take several seconds even on a fast machine: progress is reported every 0.1 s, so
        // an export that finishes in half a second cannot show more than a handful of steps
        synth(&src, 400);
        let out = d.join("out.mp4");
        let h = start(vec![clip_job(&src, 0.0, 400.0, &out, &Encoding::default())], noop());
        let mut seen: Vec<f32> = vec![];
        let t0 = std::time::Instant::now();
        while h.result().is_none() && t0.elapsed().as_secs() < 300 {
            let p = h.progress();
            if seen.last() != Some(&p) {
                seen.push(p);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        println!("{} distinct progress values in {:.1}s: {:?}", seen.len(), t0.elapsed().as_secs_f32(), seen);
        let biggest = seen.windows(2).map(|w| w[1] - w[0]).fold(0.0f32, f32::max);
        assert!(seen.len() >= 8, "only {} updates", seen.len());
        assert!(biggest < 0.2, "the biggest jump was {biggest}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn tags_go_just_before_the_output_file() {
        let tags = Tags::new(Some("Wedding"), Some("2026-11-21T10:00:00+01:00".into()));
        let j = clip_job(Path::new("/in.mp4"), 1.0, 5.0, Path::new("/o.mp4"), &Encoding::default()).tagged(&tags);
        let a = j.args.join(" ");
        assert!(a.ends_with("-metadata title=Wedding -metadata date=2026-11-21T10:00:00+01:00 /o.mp4"), "{a}");
        let j = joined_job(Path::new("/in.mp4"), &[(0.0, 2.0), (4.0, 6.0)], Path::new("/o.mp4"), &Encoding::default())
            .tagged(&Tags::default());
        assert!(j.args.join(" ").ends_with("-metadata title= /o.mp4"), "no title clears it");
    }

    #[test]
    fn exports_carry_their_tags_and_never_the_title_of_the_source() {
        need_ffmpeg!();
        let d = temp_dir("tags");
        let plain = d.join("plain.mp4");
        synth(&plain, 6);
        // a source that already has a title and a date, like a recording made with a name
        let src = d.join("src.mp4");
        let st = crate::ffmpeg::command(find_ffmpeg().unwrap())
            .args(["-v", "error", "-y", "-i"])
            .arg(&plain)
            .args(["-c", "copy", "-metadata", "title=Source title", "-metadata", "date=2020-01-02T03:04:05+00:00"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(st.success());
        let enc = Encoding::default();
        let date = Some("2020-01-02T03:04:05+00:00".to_string());

        let one = d.join("one.mp4");
        let h = start(vec![clip_job(&src, 0.0, 3.0, &one, &enc).tagged(&Tags::new(Some("Wedding"), date.clone()))], noop());
        wait(&h).unwrap();
        assert_eq!(crate::ffmpeg::read_tag(&one, "title").as_deref(), Some("Wedding"));
        assert_eq!(crate::ffmpeg::read_tag(&one, "date").as_deref(), date.as_deref());

        // no title: the source's must not leak into the export
        let joined = d.join("joined.mp4");
        let h = start(
            vec![joined_job(&src, &[(0.0, 2.0), (3.0, 5.0)], &joined, &enc).tagged(&Tags::new(None, date.clone()))],
            noop(),
        );
        wait(&h).unwrap();
        assert_eq!(crate::ffmpeg::read_tag(&joined, "title"), None);
        assert_eq!(crate::ffmpeg::read_tag(&joined, "date").as_deref(), date.as_deref());
        let _ = std::fs::remove_dir_all(d);
    }
}
