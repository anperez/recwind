//! Capture engine: one ffmpeg process that records (deinterlaced, encoded with the chosen quality profile)
//! and sends a preview.
//!
//! ffmpeg records the MP4 (fragmented H.264/AAC) and sends a low-resolution video preview
//! (rawvideo RGB) over local TCP. The monitoring audio does NOT come from that process: with the
//! encoder running it arrived in bursts and stuttered. A second, light ffmpeg reads the same
//! device just for monitoring (PipeWire/Pulse allow several readers).

use crate::audio::Shared as AudioShared;
use crate::devices::{audio_input_args, input_args, CaptureConfig};
use crate::ffmpeg::find_ffmpeg;
use crate::i18n::tr;
use crate::meta::Tags;
use crate::quality::{Encoding, CAPTURE_FRAG_DURATION, CAPTURE_MOVFLAGS};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PV_W: usize = 640;
pub const PV_H: usize = 480;
pub const PV_FPS: u32 = 12;
const FRAME_BYTES: usize = PV_W * PV_H * 3;

pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

/// ffmpeg ended without us asking it to.
pub struct Exit {
    pub code: i32,
    pub log: String,
}

type Repaint = Arc<dyn Fn() + Send + Sync>;

/// A running ffmpeg with its stdin (to send `q`) and the tail of its stderr.
struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
    log: Arc<Mutex<String>>,
}

fn spawn_logged(mut cmd: Command) -> std::io::Result<Proc> {
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    let stdin = child.stdin.take();
    let log = Arc::new(Mutex::new(String::new()));
    if let Some(mut err) = child.stderr.take() {
        let log = log.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut l = log.lock().unwrap();
                l.push_str(&String::from_utf8_lossy(&buf[..n]));
                if l.len() > 2000 {
                    let cut = l.len() - 2000;
                    let cut = (cut..l.len()).find(|i| l.is_char_boundary(*i)).unwrap_or(l.len());
                    l.drain(..cut);
                }
            }
        });
    }
    Ok(Proc { child, stdin, log })
}

impl Proc {
    /// Ask ffmpeg to finish (the `q` key finalizes the MP4) and wait for it; kill it if it hangs.
    fn stop(&mut self) {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"q");
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The ffmpeg arguments: record to `out` (if given) with `enc`, and always send the preview to `port`.
pub fn build_args(
    inputs: Vec<String>,
    out: Option<&Path>,
    max_s: Option<u64>,
    enc: &Encoding,
    tags: &Tags,
    port: u16,
) -> Vec<String> {
    let pv = format!("fps={PV_FPS},scale={PV_W}:{PV_H},format=rgb24[pvo]");
    // The recording's own filter (if the profile has one) only touches the recording, not the preview.
    let graph = match (out.is_some(), &enc.filter) {
        (true, Some(f)) => format!("[0:v]yadif,split=2[r0][pvi];[r0]{f}[rec];[pvi]{pv}"),
        (true, None) => format!("[0:v]yadif,split=2[rec][pvi];[pvi]{pv}"),
        (false, _) => format!("[0:v]yadif,{pv}"),
    };
    let tlim: Vec<String> = max_s.map(|s| vec!["-t".to_string(), s.to_string()]).unwrap_or_default();

    let mut args: Vec<String> = ["-hide_banner", "-nostats", "-loglevel", "warning", "-y"].map(String::from).to_vec();
    args.extend(inputs);
    args.extend(["-filter_complex".to_string(), graph]);
    if let Some(out) = out {
        args.extend(["-map", "[rec]", "-map", "1:a"].map(String::from));
        args.extend(enc.args.iter().cloned());
        args.extend(tags.args());
        // after the user's options, so it always wins: a recording must survive a power cut
        args.extend(["-movflags".to_string(), CAPTURE_MOVFLAGS.to_string()]);
        args.extend(["-frag_duration".to_string(), CAPTURE_FRAG_DURATION.to_string()]);
        args.extend(tlim.clone());
        args.push(out.display().to_string());
    }
    args.extend(["-map", "[pvo]"].map(String::from));
    args.extend(tlim);
    args.extend(["-f".to_string(), "rawvideo".to_string(), format!("tcp://127.0.0.1:{port}")]);
    args
}

pub struct Capture {
    ffmpeg: Option<std::path::PathBuf>,
    port: u16,
    latest: Arc<Mutex<Option<Frame>>>,
    proc: Option<Proc>,
    monitor: Option<(String, Child)>,
    audio: Option<Arc<AudioShared>>,
    audio_rate: u32,
}

impl Capture {
    /// `audio` is where the monitor sound goes (None = no monitoring).
    pub fn new(repaint: Repaint, audio: Option<(Arc<AudioShared>, u32)>) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let latest: Arc<Mutex<Option<Frame>>> = Arc::new(Mutex::new(None));
        {
            let latest = latest.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().map_while(Result::ok) {
                    let (latest, repaint) = (latest.clone(), repaint.clone());
                    std::thread::spawn(move || read_frames(stream, latest, repaint));
                }
            });
        }
        let (audio, audio_rate) = match audio {
            Some((a, r)) => (Some(a), r),
            None => (None, 48000),
        };
        Ok(Capture { ffmpeg: find_ffmpeg(), port, latest, proc: None, monitor: None, audio, audio_rate })
    }

    /// The newest preview frame, if there is one not yet taken.
    pub fn take_frame(&self) -> Option<Frame> {
        self.latest.lock().unwrap().take()
    }

    /// Start ffmpeg. With `out`, it also records to that file (at most `max_s` seconds).
    pub fn run(&mut self, cfg: &CaptureConfig, out: Option<&Path>, max_s: Option<u64>) -> Result<(), String> {
        let inputs = input_args(cfg)?;
        self.ensure_monitor(cfg);
        self.run_with_inputs(inputs, out, max_s, &cfg.encoding, &cfg.tags)
    }

    /// Like `run`, with the ffmpeg input arguments given (input 0 = video, input 1 = audio).
    pub fn run_with_inputs(
        &mut self,
        inputs: Vec<String>,
        out: Option<&Path>,
        max_s: Option<u64>,
        enc: &Encoding,
        tags: &Tags,
    ) -> Result<(), String> {
        self.stop();
        let ffmpeg = self.ffmpeg.clone().ok_or_else(|| tr("ffmpeg was not found in PATH").to_string())?;
        let args = build_args(inputs, out, max_s, enc, tags, self.port);
        let mut cmd = crate::ffmpeg::command(ffmpeg);
        cmd.args(args);
        self.proc = Some(spawn_logged(cmd).map_err(|e| e.to_string())?);
        Ok(())
    }

    /// Stop ffmpeg cleanly and wait for it to exit. Blocks for well under a second normally.
    pub fn stop(&mut self) {
        if let Some(mut p) = self.proc.take() {
            p.stop();
        }
    }

    /// If ffmpeg ended by itself (error, or the recording hit its time limit), say so once.
    pub fn poll_exit(&mut self) -> Option<Exit> {
        let status = self.proc.as_mut()?.child.try_wait().ok()??;
        let p = self.proc.take()?;
        std::thread::sleep(Duration::from_millis(30)); // let the stderr reader catch up
        let log = p.log.lock().unwrap().trim().to_string();
        Some(Exit { code: status.code().unwrap_or(-1), log })
    }

    fn ensure_monitor(&mut self, cfg: &CaptureConfig) {
        let Some(audio) = self.audio.clone() else { return };
        if let Some((dev, child)) = &mut self.monitor {
            if *dev == cfg.audio && matches!(child.try_wait(), Ok(None)) {
                return;
            }
        }
        self.stop_monitor();
        let Some(ffmpeg) = self.ffmpeg.clone() else { return };
        let rate = self.audio_rate.to_string();
        let child = crate::ffmpeg::command(ffmpeg)
            .args(["-hide_banner", "-nostats", "-loglevel", "error"])
            .args(audio_input_args(cfg))
            .args(["-f", "s16le", "-ar", &rate, "-ac", "2", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            if let Some(mut stdout) = child.stdout.take() {
                std::thread::spawn(move || {
                    let mut buf = [0u8; 3840]; // 960 stereo frames
                    let rate_frames = 48000usize;
                    while stdout.read_exact(&mut buf).is_ok() {
                        let samples = crate::audio::s16le_samples(&buf);
                        audio.push(&samples, rate_frames / 4); // keep at most ~250 ms: stay live
                    }
                });
            }
            self.monitor = Some((cfg.audio.clone(), child));
        }
    }

    fn stop_monitor(&mut self) {
        if let Some((_, mut child)) = self.monitor.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn shutdown(&mut self) {
        self.stop();
        self.stop_monitor();
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Read raw RGB frames from ffmpeg and keep only the newest, so the UI never falls behind.
fn read_frames(mut stream: TcpStream, latest: Arc<Mutex<Option<Frame>>>, repaint: Repaint) {
    let mut buf = vec![0u8; FRAME_BYTES];
    while stream.read_exact(&mut buf).is_ok() {
        *latest.lock().unwrap() = Some(Frame { width: PV_W, height: PV_H, rgb: buf.clone() });
        repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{need_ffmpeg, stream_duration, temp_dir};

    /// Synthetic real-time inputs standing in for a capture card.
    fn fake_inputs() -> Vec<String> {
        [
            "-re",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=25,format=yuv422p",
            "-re",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
        ]
        .map(String::from)
        .to_vec()
    }

    fn noop() -> Repaint {
        Arc::new(|| {})
    }

    /// Wait until `min` preview frames have arrived, or fail after `secs`. A busy or small machine can
    /// be slow to start ffmpeg, so tests wait for the thing itself and not for a fixed time.
    fn wait_frames(c: &Capture, min: usize, secs: u64) -> usize {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut n = 0;
        while n < min && Instant::now() < end {
            if c.take_frame().is_some() {
                n += 1;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        n
    }

    #[test]
    fn preview_delivers_frames() {
        need_ffmpeg!();
        let mut c = Capture::new(noop(), None).unwrap();
        c.run_with_inputs(fake_inputs(), None, None, &Encoding::default(), &Tags::default()).unwrap();
        let n = wait_frames(&c, 8, 30);
        c.stop();
        assert!(n >= 8, "only {n} preview frames arrived");
    }

    #[test]
    fn recording_writes_a_finalized_file_and_keeps_previewing() {
        need_ffmpeg!();
        let d = temp_dir("rec");
        let out = d.join("tape.part1.mp4");
        let mut c = Capture::new(noop(), None).unwrap();
        c.run_with_inputs(fake_inputs(), Some(&out), None, &Encoding::default(), &Tags::default()).unwrap();
        let n = wait_frames(&c, 8, 30);
        assert!(c.poll_exit().is_none());
        c.stop(); // graceful: the MP4 must be finalized
        assert!(n >= 8, "the preview should keep running while recording ({n} frames)");
        // how much was recorded depends on how fast the machine is: it only has to be a real, closed file
        let v = stream_duration(&out, "v");
        assert!(v > 0.2 && v < 30.0, "video duration {v}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_recording_carries_its_title_and_date() {
        need_ffmpeg!();
        let d = temp_dir("rec-tags");
        let out = d.join("tape.mp4");
        let tags = Tags::new(Some("Holidays 1994"), Some("2026-11-21T15:30:00+01:00".into()));
        let mut c = Capture::new(noop(), None).unwrap();
        c.run_with_inputs(fake_inputs(), Some(&out), None, &Encoding::default(), &tags).unwrap();
        wait_frames(&c, 8, 30);
        c.stop();
        assert_eq!(crate::ffmpeg::read_tag(&out, "title").as_deref(), Some("Holidays 1994"));
        assert_eq!(crate::ffmpeg::read_tag(&out, "date").as_deref(), Some("2026-11-21T15:30:00+01:00"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_time_limit_ends_ffmpeg_and_is_reported() {
        need_ffmpeg!();
        let d = temp_dir("limit");
        let out = d.join("lim.mp4");
        let mut c = Capture::new(noop(), None).unwrap();
        c.run_with_inputs(fake_inputs(), Some(&out), Some(2), &Encoding::default(), &Tags::default()).unwrap();
        let mut exit = None;
        for _ in 0..600 {
            exit = c.poll_exit();
            if exit.is_some() {
                break;
            }
            let _ = c.take_frame();
            std::thread::sleep(Duration::from_millis(100));
        }
        let e = exit.expect("ffmpeg should have ended by itself");
        assert_eq!(e.code, 0, "{}", e.log);
        // asked for 2 s: a slow machine records less, but never more
        let v = stream_duration(&out, "v");
        assert!(v > 0.2 && v < 3.0, "video duration {v}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_failing_input_reports_the_error() {
        need_ffmpeg!();
        let mut c = Capture::new(noop(), None).unwrap();
        let bad = ["-f", "v4l2", "-i", "/dev/does-not-exist", "-f", "lavfi", "-i", "anullsrc"].map(String::from).to_vec();
        c.run_with_inputs(bad, None, None, &Encoding::default(), &Tags::default()).unwrap();
        let mut exit = None;
        for _ in 0..300 {
            exit = c.poll_exit();
            if exit.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let e = exit.expect("ffmpeg should have failed");
        assert_ne!(e.code, 0);
        assert!(!e.log.is_empty());
    }

    /// Needs the real capture card, so it only runs with `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_device_records_and_monitors_audio() {
        need_ffmpeg!();
        use crate::devices::{audio_devices, video_devices};
        let video = video_devices()
            .into_iter()
            .find(|d| d.label.contains("cx231xx") || d.label.contains("Elgato"))
            .expect("capture card not found");
        let audio = audio_devices()
            .into_iter()
            .find(|d| d.label.contains("Capture") || d.value.contains("Elgato"))
            .expect("capture audio not found");
        println!("video: {}  audio: {}", video.label, audio.label);
        let cfg = CaptureConfig { video: video.value, audio: audio.value, standard: "PAL".into(), ..Default::default() };

        let out = crate::audio::AudioOut::new().expect("audio output");
        println!("audio output rate: {} Hz", out.rate);
        let mut c = Capture::new(noop(), Some((out.shared.clone(), out.rate))).unwrap();
        let d = temp_dir("real");
        let file = d.join("real.part1.mp4");

        c.run(&cfg, None, None).unwrap(); // preview only
        std::thread::sleep(Duration::from_millis(1500));
        c.run(&cfg, Some(&file), None).unwrap(); // now recording
                                                 // sample the monitor buffer for 5 s while recording
        let (mut min_buf, mut max_buf, mut empty, mut samples) = (usize::MAX, 0usize, 0usize, 0usize);
        let (mut frames, p0) = (0usize, out.shared.played_frames());
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if c.take_frame().is_some() {
                frames += 1;
            }
            let b = out.shared.buffered_frames();
            min_buf = min_buf.min(b);
            max_buf = max_buf.max(b);
            empty += (b == 0) as usize;
            samples += 1;
            std::thread::sleep(Duration::from_millis(10));
        }
        let played = out.shared.played_frames() - p0;
        c.stop();
        if let Some(e) = c.poll_exit() {
            println!("ffmpeg ended by itself (code {}): {}", e.code, e.log);
        }
        println!("preview frames while recording: {frames}");
        println!(
            "monitor buffer: min {min_buf} max {max_buf} frames ({:.0}-{:.0} ms); empty in {empty}/{samples} samples",
            min_buf as f64 / 48.0,
            max_buf as f64 / 48.0
        );
        println!("audio played during the 5 s: {played} frames ({:.2} s)", played as f64 / out.rate as f64);
        let v = stream_duration(&file, "v");
        let a = stream_duration(&file, "a");
        println!("recorded file: video {v:.2} s, audio {a:.2} s");
        assert!(frames > 20, "preview should keep running while recording");
        assert!(v > 3.0, "recording too short: {v}");
        assert!(played as f64 > 3.0 * out.rate as f64, "the monitor should play continuously");
        let _ = std::fs::remove_dir_all(d);
    }

    // ---- quality profiles

    fn args_text(enc: &Encoding, out: Option<&Path>) -> String {
        build_args(
            vec!["-f".into(), "lavfi".into(), "-i".into(), "x".into(), "-i".into(), "y".into()],
            out,
            None,
            enc,
            &Tags::default(),
            9999,
        )
        .join(" ")
    }

    #[test]
    fn the_profile_filter_only_touches_the_recording_not_the_preview() {
        use crate::quality::Quality;
        let out = Path::new("/o.mp4");
        let low = args_text(&Encoding::for_profile(Quality::Low), Some(out));
        assert!(low.contains("[0:v]yadif,split=2[r0][pvi];[r0]hqdn3d=2:1.5:3:3[rec];[pvi]fps=12"), "{low}");
        assert!(low.contains("-map [rec] -map 1:a -c:v libx264 -crf 24"), "{low}");
        // High has no filter: the graph is exactly what the app always used
        let high = args_text(&Encoding::for_profile(Quality::High), Some(out));
        assert!(high.contains("[0:v]yadif,split=2[rec][pvi];[pvi]fps=12"), "{high}");
        // without a recording there is no filter at all, whatever the profile: the preview stays light
        let preview = args_text(&Encoding::for_profile(Quality::Low), None);
        assert!(!preview.contains("hqdn3d") && preview.contains("[0:v]yadif,fps=12"), "{preview}");
    }

    #[test]
    fn custom_options_cannot_remove_the_fragmented_mp4_flags() {
        let enc = Encoding::from_settings(crate::quality::Quality::Custom, "-c:v libx264 -crf 30 -movflags +faststart").unwrap();
        let a = args_text(&enc, Some(Path::new("/o.mp4")));
        // the app's flags come after the user's, so ffmpeg uses them
        let user = a.find("-movflags +faststart").unwrap();
        let ours = a.find("-movflags +frag_keyframe+empty_moov").unwrap();
        assert!(ours > user, "{a}");
        assert!(a.contains("-frag_duration 1000000"), "{a}");
        assert!(a.ends_with("-f rawvideo tcp://127.0.0.1:9999"), "the preview output must stay last: {a}");
    }

    /// Record exactly 3 s of the synthetic source with `enc`, as fast as the machine can: no `-re`, so
    /// there is no real-time pacing. The same content for every profile makes the sizes comparable, and
    /// the result does not depend on how fast the machine is. Returns (bytes, video seconds, dir).
    fn record_with(enc: &Encoding, name: &str) -> (u64, f64, std::path::PathBuf) {
        let d = temp_dir(name);
        let out = d.join("r.mp4");
        let mut c = Capture::new(noop(), None).unwrap();
        let inputs = [
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=25,format=yuv422p",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
        ]
        .map(String::from)
        .to_vec();
        c.run_with_inputs(inputs, Some(&out), Some(3), enc, &Tags::default()).unwrap();
        let end = Instant::now() + Duration::from_secs(300);
        let exit = loop {
            if let Some(e) = c.poll_exit() {
                break e;
            }
            assert!(Instant::now() < end, "ffmpeg did not finish");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(exit.code, 0, "{}", exit.log);
        let secs = stream_duration(&out, "v");
        (std::fs::metadata(&out).unwrap().len(), secs, d)
    }

    #[test]
    fn lower_quality_profiles_make_smaller_recordings() {
        need_ffmpeg!();
        use crate::quality::Quality;
        // Compare bits per second, not bytes: each recording lasts as long as the machine allowed
        let rate = |(bytes, secs, _): &(u64, f64, std::path::PathBuf)| *bytes as f64 * 8.0 / secs.max(0.1) / 1000.0;
        let (h, m, l) = (
            record_with(&Encoding::for_profile(Quality::High), "q-high"),
            record_with(&Encoding::for_profile(Quality::Medium), "q-medium"),
            record_with(&Encoding::for_profile(Quality::Low), "q-low"),
        );
        let (high, medium, low) = (rate(&h), rate(&m), rate(&l));
        println!("High {high:.0} kbps, Medium {medium:.0} kbps, Low {low:.0} kbps");
        // The exact ratios depend on the x264 version, so leave room: each step must clearly shrink the file
        assert!(medium < high * 0.95, "Medium ({medium:.0} kbps) should be smaller than High ({high:.0})");
        assert!(low < medium * 0.95, "Low ({low:.0} kbps) should be smaller than Medium ({medium:.0})");
        assert!(low < high * 0.85, "Low ({low:.0} kbps) should be well below High ({high:.0})");
        for r in [h, m, l] {
            let _ = std::fs::remove_dir_all(r.2);
        }
    }

    #[test]
    fn custom_options_are_really_used() {
        need_ffmpeg!();
        let enc = Encoding::from_settings(
            crate::quality::Quality::Custom,
            "-c:v libx264 -crf 35 -preset ultrafast -pix_fmt yuv420p -c:a aac -b:a 64k",
        )
        .unwrap();
        let (_, _, d) = record_with(&enc, "q-custom");
        let probe = crate::ffmpeg::command(crate::ffmpeg::find_ffprobe().unwrap())
            .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=codec_name,bit_rate", "-of", "csv=p=0"])
            .arg(d.join("r.mp4"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&probe.stdout).to_string();
        let kbps: f64 = text.trim().split(',').nth(1).and_then(|b| b.parse::<f64>().ok()).unwrap_or(0.0) / 1000.0;
        assert!(text.starts_with("aac"), "{text}");
        assert!(kbps > 0.0 && kbps < 90.0, "the audio should be ~64 kbps, not the profile's 192: {text}");
        // and it is still a fragmented MP4 (it has movie fragments)
        let atoms = std::fs::read(d.join("r.mp4")).unwrap();
        assert!(atoms.windows(4).any(|w| w == b"moof"), "the file is not fragmented");
        let _ = std::fs::remove_dir_all(d);
    }
}
