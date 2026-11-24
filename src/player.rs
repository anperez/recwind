//! Editor playback. ffmpeg decodes the file in real time (`-re`) and sends raw video frames and
//! 16-bit stereo audio over local TCP. The audio device is the clock: the position is how much
//! audio has actually been played. Paused seeks grab a single frame.

use crate::audio::Shared as AudioShared;
use crate::capture::Frame;
use crate::ffmpeg::{find_ffmpeg, MediaInfo};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

type Repaint = Arc<dyn Fn() + Send + Sync>;
type AudioSink = (Arc<AudioShared>, u32);

/// Size the frames are decoded at: at most 480 lines, with the aspect ratio the file should show.
pub fn display_size(info: &MediaInfo) -> (usize, usize) {
    let h = (info.height as usize).clamp(2, 480) & !1;
    let w = (((h as f64 * info.dar) / 2.0).round() as usize * 2).max(2); // nearest even width
    (w, h)
}

pub struct Player {
    path: PathBuf,
    pub info: MediaInfo,
    ffmpeg: Option<PathBuf>,
    pub size: (usize, usize),
    audio: Option<AudioSink>,
    repaint: Repaint,

    playing: bool,
    pos_base: f64,
    played_base: u64,
    wall_start: Instant,
    paused_pos: f64,

    gen: Arc<AtomicU64>,
    proc: Option<Child>,
    frame: Arc<Mutex<Option<Frame>>>,
    vport: u16,
    aport: u16,

    grab_busy: Arc<AtomicBool>,
    grab_pending: Option<f64>,
    pub error: Option<String>,
}

impl Player {
    pub fn new(path: PathBuf, info: MediaInfo, audio: Option<AudioSink>, repaint: Repaint) -> std::io::Result<Player> {
        let size = display_size(&info);
        let gen = Arc::new(AtomicU64::new(0));
        let frame: Arc<Mutex<Option<Frame>>> = Arc::new(Mutex::new(None));

        let vl = TcpListener::bind("127.0.0.1:0")?;
        let vport = vl.local_addr()?.port();
        {
            let (gen, frame, repaint) = (gen.clone(), frame.clone(), repaint.clone());
            std::thread::spawn(move || {
                for mut stream in vl.incoming().map_while(Result::ok) {
                    let (gen, frame, repaint) = (gen.clone(), frame.clone(), repaint.clone());
                    let my_gen = gen.load(Ordering::SeqCst);
                    std::thread::spawn(move || {
                        let mut buf = vec![0u8; size.0 * size.1 * 3];
                        while stream.read_exact(&mut buf).is_ok() {
                            if gen.load(Ordering::SeqCst) != my_gen {
                                break; // a newer playback started: these frames are stale
                            }
                            *frame.lock().unwrap() = Some(Frame { width: size.0, height: size.1, rgb: buf.clone() });
                            repaint();
                        }
                    });
                }
            });
        }

        let al = TcpListener::bind("127.0.0.1:0")?;
        let aport = al.local_addr()?.port();
        if let Some((shared, _)) = audio.clone() {
            let gen = gen.clone();
            std::thread::spawn(move || {
                for mut stream in al.incoming().map_while(Result::ok) {
                    let (gen, shared) = (gen.clone(), shared.clone());
                    let my_gen = gen.load(Ordering::SeqCst);
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 3840];
                        while stream.read_exact(&mut buf).is_ok() {
                            if gen.load(Ordering::SeqCst) != my_gen {
                                break;
                            }
                            let samples = crate::audio::s16le_samples(&buf);
                            shared.push(&samples, 96000); // up to 2 s: ffmpeg runs in real time
                        }
                    });
                }
            });
        }

        Ok(Player {
            path,
            info,
            ffmpeg: find_ffmpeg(),
            size,
            audio,
            repaint,
            playing: false,
            pos_base: 0.0,
            played_base: 0,
            wall_start: Instant::now(),
            paused_pos: 0.0,
            gen,
            proc: None,
            frame,
            vport,
            aport,
            grab_busy: Arc::new(AtomicBool::new(false)),
            grab_pending: None,
            error: None,
        })
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Current position in seconds.
    pub fn position(&self) -> f64 {
        if !self.playing {
            return self.paused_pos;
        }
        let elapsed = match &self.audio {
            Some((shared, rate)) if self.info.has_audio => {
                (shared.played_frames().saturating_sub(self.played_base)) as f64 / *rate as f64
            }
            _ => self.wall_start.elapsed().as_secs_f64(),
        };
        (self.pos_base + elapsed).min(self.info.duration)
    }

    /// The newest frame to show, if there is one not yet taken.
    pub fn take_frame(&self) -> Option<Frame> {
        self.frame.lock().unwrap().take()
    }

    fn stop_proc(&mut self) {
        if let Some(mut c) = self.proc.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Start playing from `from` seconds.
    pub fn play(&mut self, from: f64) {
        self.stop_proc();
        let Some(ff) = self.ffmpeg.clone() else {
            self.error = Some("ffmpeg not found".into());
            return;
        };
        let from = from.clamp(0.0, self.info.duration);
        self.gen.fetch_add(1, Ordering::SeqCst);
        if let Some((shared, _)) = &self.audio {
            shared.clear();
            self.played_base = shared.played_frames();
        }
        self.pos_base = from;
        self.wall_start = Instant::now();
        self.paused_pos = from;
        self.error = None;

        let (w, h) = self.size;
        let mut cmd = crate::ffmpeg::command(ff);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostats", "-ss", &format!("{from:.3}"), "-re", "-i"])
            .arg(&self.path)
            .args(["-map", "0:v:0", "-vf", &format!("scale={w}:{h}"), "-pix_fmt", "rgb24", "-f", "rawvideo"])
            .arg(format!("tcp://127.0.0.1:{}", self.vport));
        if let (Some((_, rate)), true) = (&self.audio, self.info.has_audio) {
            cmd.args(["-map", "0:a:0", "-f", "s16le", "-ar", &rate.to_string(), "-ac", "2"])
                .arg(format!("tcp://127.0.0.1:{}", self.aport));
        }
        match cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(c) => {
                self.proc = Some(c);
                self.playing = true;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn pause(&mut self) {
        if self.playing {
            self.paused_pos = self.position();
            self.stop_proc();
            self.playing = false;
            if let Some((s, _)) = &self.audio {
                s.clear();
            }
        }
    }

    pub fn seek(&mut self, t: f64) {
        let t = t.clamp(0.0, self.info.duration);
        if self.playing {
            self.play(t);
        } else {
            self.paused_pos = t;
            self.grab_pending = Some(t);
            self.start_grab_if_idle();
        }
    }

    /// Call every UI frame: starts pending frame grabs and notices the end of playback.
    pub fn update(&mut self) {
        self.start_grab_if_idle();
        if !self.playing {
            return;
        }
        let finished = match self.proc.as_mut().map(|c| c.try_wait()) {
            Some(Ok(Some(status))) => Some(status.success()),
            Some(Err(_)) | None => Some(false),
            _ => None,
        };
        if let Some(ok) = finished {
            // let the audio that is already buffered play out before declaring the end
            let drained = self.audio.as_ref().map(|(s, _)| s.buffered_frames() == 0).unwrap_or(true);
            if drained {
                let pos = self.position();
                self.playing = false;
                self.proc = None;
                self.paused_pos = if ok { self.info.duration.min(pos.max(self.info.duration - 0.5)) } else { pos };
                if !ok {
                    self.error = Some("playback stopped".into());
                }
            }
        }
    }

    fn start_grab_if_idle(&mut self) {
        if self.grab_busy.load(Ordering::SeqCst) {
            return;
        }
        let (Some(t), Some(ff)) = (self.grab_pending.take(), self.ffmpeg.clone()) else { return };
        self.grab_busy.store(true, Ordering::SeqCst);
        let (w, h) = self.size;
        let (path, frame, busy, repaint) = (self.path.clone(), self.frame.clone(), self.grab_busy.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            if let Some(rgb) = grab_frame(&ff, &path, t, w, h) {
                *frame.lock().unwrap() = Some(Frame { width: w, height: h, rgb });
            }
            busy.store(false, Ordering::SeqCst);
            repaint();
        });
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop_proc();
    }
}

/// One RGB frame at `t` seconds, scaled to `w`x`h`.
pub fn grab_frame(ffmpeg: &std::path::Path, path: &std::path::Path, t: f64, w: usize, h: usize) -> Option<Vec<u8>> {
    let mut child = crate::ffmpeg::command(ffmpeg)
        .args(["-v", "error", "-ss", &format!("{t:.3}"), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-an", "-vf", &format!("scale={w}:{h}"), "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut buf = Vec::with_capacity(w * h * 3);
    child.stdout.take()?.read_to_end(&mut buf).ok()?;
    let _ = child.wait();
    let _ = std::io::stdout().flush();
    (buf.len() == w * h * 3).then_some(buf)
}

/// Thumbnails for the timeline: `n` frames spread over the video, grabbed one at a time in the
/// background and delivered through `rx` as (index, width, height, rgb).
pub struct Thumbs {
    pub rx: std::sync::mpsc::Receiver<(usize, usize, usize, Vec<u8>)>,
    stop: Arc<AtomicBool>,
}

pub const THUMB_H: usize = 64;

impl Thumbs {
    pub fn start(path: PathBuf, info: &MediaInfo, n: usize, repaint: Repaint) -> Thumbs {
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (stop2, duration) = (stop.clone(), info.duration);
        let tw = (((THUMB_H as f64 * info.dar) / 2.0).round() as usize * 2).max(2);
        if let Some(ff) = find_ffmpeg() {
            std::thread::spawn(move || {
                let slot = duration / n as f64;
                for i in 0..n {
                    if stop2.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Some(rgb) = grab_frame(&ff, &path, (i as f64 + 0.5) * slot, tw, THUMB_H) {
                        if tx.send((i, tw, THUMB_H, rgb)).is_err() {
                            return;
                        }
                        repaint();
                    }
                }
            });
        }
        Thumbs { rx, stop }
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffmpeg::probe;
    use crate::testutil::{need_ffmpeg, synth, temp_dir};
    use std::time::Duration;

    fn noop() -> Repaint {
        Arc::new(|| {})
    }

    #[test]
    fn display_size_follows_the_aspect_ratio() {
        let pal = MediaInfo { duration: 1.0, width: 720, height: 576, dar: 4.0 / 3.0, has_audio: true };
        assert_eq!(display_size(&pal), (640, 480));
        let hd = MediaInfo { duration: 1.0, width: 1920, height: 1080, dar: 16.0 / 9.0, has_audio: true };
        assert_eq!(display_size(&hd), (854, 480));
    }

    #[test]
    fn grabs_a_single_frame_when_paused() {
        need_ffmpeg!();
        let d = temp_dir("grab");
        let f = d.join("v.mp4");
        synth(&f, 6);
        let info = probe(&f).unwrap();
        let mut p = Player::new(f, info, None, noop()).unwrap();
        p.seek(3.0);
        let mut got = None;
        for _ in 0..300 {
            p.update();
            got = got.or(p.take_frame());
            if got.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let fr = got.expect("no frame was grabbed");
        assert_eq!((fr.width, fr.height), p.size);
        assert!(fr.rgb.iter().any(|&b| b > 10), "the frame is black");
        assert_eq!(p.position(), 3.0);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn plays_in_real_time_with_the_audio_clock() {
        need_ffmpeg!();
        let d = temp_dir("play");
        let f = d.join("v.mp4");
        synth(&f, 10);
        let info = probe(&f).unwrap();
        let audio = AudioShared::new_for_test();
        let mut p = Player::new(f, info, Some((audio.clone(), 48000)), noop()).unwrap();
        p.play(2.0);
        // Act as a sound card: every tick it plays what is due by the clock, and only if there is audio
        // to play. If ffmpeg is slow to start, the time is lost as silence: a card never catches up.
        let start = Instant::now();
        let mut last = Instant::now();
        let (mut frames, mut played) = (0usize, 0usize);
        // wait for the thing itself (1.5 s of audio actually played), not for a fixed time: a busy
        // machine may take a while to start ffmpeg
        while played < 72_000 && start.elapsed() < Duration::from_secs(40) {
            let due = (last.elapsed().as_secs_f64() * 48000.0) as usize;
            last = Instant::now();
            let n = due.min(audio.buffered_frames());
            audio.simulate_play(n);
            played += n;
            p.update();
            if p.take_frame().is_some() {
                frames += 1;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let elapsed = start.elapsed().as_secs_f64();
        let pos = p.position();
        p.pause();
        assert!(p.error.is_none(), "{:?}", p.error);
        assert!(played >= 72_000, "only {played} audio frames played in {elapsed:.1} s");
        assert!(frames >= 10, "only {frames} video frames while 1.5 s of audio played");
        // the position is 2.0 s (where it started) plus what the sound card played: that is the clock
        assert!((pos - (2.0 + played as f64 / 48000.0)).abs() < 0.01, "position {pos}, played {played}");
        // and it ran in real time: 1.5 s of audio cannot have gone by faster than that
        assert!(elapsed >= 1.4, "1.5 s of audio played in only {elapsed:.2} s: -re is not pacing it");
        assert!(!p.is_playing() && (p.position() - pos).abs() < 0.2);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn reaching_the_end_stops_playback() {
        need_ffmpeg!();
        let d = temp_dir("end");
        let f = d.join("v.mp4");
        synth(&f, 4);
        let info = probe(&f).unwrap();
        let mut p = Player::new(f, info, None, noop()).unwrap();
        p.play(2.5);
        let start = Instant::now();
        while p.is_playing() && start.elapsed() < Duration::from_secs(120) {
            p.update();
            let _ = p.take_frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!p.is_playing(), "playback should have ended");
        assert!(p.position() > 3.3, "ended at {}", p.position());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn thumbnails_arrive() {
        need_ffmpeg!();
        let d = temp_dir("thumbs");
        let f = d.join("v.mp4");
        synth(&f, 10);
        let info = probe(&f).unwrap();
        let t = Thumbs::start(f, &info, 6, noop());
        let mut got = vec![];
        let start = Instant::now();
        while got.len() < 6 && start.elapsed() < Duration::from_secs(120) {
            if let Ok(x) = t.rx.recv_timeout(Duration::from_millis(200)) {
                got.push(x.0);
            }
        }
        got.sort();
        assert_eq!(got, [0, 1, 2, 3, 4, 5]);
        let _ = std::fs::remove_dir_all(d);
    }
}
