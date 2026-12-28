//! A recording session, without any user interface: preview, record, pause, resume, stop, join the
//! segments, watch for the end of the tape, and say what happened as events.
//!
//! The capture screen drives it and draws it; something without a window (a server) could drive it the
//! same way. Call `poll` often: it returns the newest preview frame and moves everything along.

use crate::audio::Shared as AudioShared;
use crate::capture::{Capture, Frame};
use crate::detector::{Detector, Signal, Transition};
use crate::devices::CaptureConfig;
use crate::events::{Event, StopReason};
use crate::i18n::{tr, trf};
use crate::meta::Tags;
use crate::recorder::{self, Finalized};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Repaint = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RecState {
    Idle,
    Recording,
    Paused,
    /// The segments are being joined in the background.
    Finalizing,
}

/// What to do when the tape ends (no picture for a while).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TapeEndAction {
    Off,
    /// only tell (an event), and keep recording
    Notify,
    /// stop, and cut the recording where the picture went
    Stop,
}

impl TapeEndAction {
    pub const ALL: [TapeEndAction; 3] = [TapeEndAction::Stop, TapeEndAction::Notify, TapeEndAction::Off];

    pub fn key(self) -> &'static str {
        match self {
            TapeEndAction::Off => "off",
            TapeEndAction::Notify => "notify",
            TapeEndAction::Stop => "stop",
        }
    }

    pub fn from_key(k: &str) -> TapeEndAction {
        match k {
            "off" => TapeEndAction::Off,
            "notify" => TapeEndAction::Notify,
            _ => TapeEndAction::Stop,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TapeEnd {
    pub action: TapeEndAction,
    /// how long without a picture counts as the end
    pub hold: Duration,
}

/// How a recording is made: the inputs and encoding, the maximum duration, and the end of the tape.
#[derive(Clone, Debug)]
pub struct Plan {
    pub cfg: CaptureConfig,
    pub limit: Duration,
    pub tape_end: TapeEnd,
}

/// Seconds of "no picture" kept after the picture went when cutting at the end of a tape. The moment the
/// picture went is known to within a frame or two of the preview, so a little margin keeps all of the tape.
pub const TAPE_END_MARGIN: f64 = 2.0;
/// How long a picture must last to count as one.
const PICTURE_HOLD: Duration = Duration::from_secs(2);
/// A blank shorter than this is not worth mentioning on screen (fades, cuts between scenes).
const SHOW_BLANK_AFTER: Duration = Duration::from_secs(3);

pub struct Session {
    capture: Option<Capture>,
    pub state: RecState,
    pub final_path: PathBuf,
    /// title and date of the recording in progress
    pub tags: Tags,
    segments: Vec<PathBuf>,
    acc: Duration,
    seg_start: Option<Instant>,
    /// what the clock said when the user set the counter to 0
    counter_zero: Duration,
    /// size on disk of the recording so far (all its segments), refreshed twice a second
    pub size_bytes: u64,
    size_polled: Instant,
    /// the last file saved
    pub last_saved: Option<PathBuf>,
    /// the last file saved, until a video is opened in the editor
    pub unseen: Option<PathBuf>,
    repaint: Repaint,
    finalizing: Option<Receiver<Finalized>>,
    /// what is being previewed or recorded
    cfg: CaptureConfig,
    plan: Option<Plan>,
    detector: Detector,
    stop_reason: StopReason,
    /// seconds to keep when the recording is cut at the end of the tape
    keep: Option<f64>,
    /// one line saying what is going on
    pub status: String,
    /// something that went wrong and the user must see
    pub error: Option<String>,
    events: Vec<Event>,
    /// For tests: ffmpeg input arguments standing in for the capture card.
    pub test_inputs: Option<Vec<String>>,
}

impl Session {
    /// `audio` is where the monitor sound goes (None = no monitoring).
    pub fn new(repaint: Repaint, audio: Option<(Arc<AudioShared>, u32)>) -> Self {
        let now = Instant::now();
        Session {
            capture: Capture::new(repaint.clone(), audio).ok(),
            state: RecState::Idle,
            final_path: PathBuf::new(),
            tags: Tags::default(),
            segments: vec![],
            acc: Duration::ZERO,
            seg_start: None,
            counter_zero: Duration::ZERO,
            size_bytes: 0,
            size_polled: now,
            last_saved: None,
            unseen: None,
            repaint,
            finalizing: None,
            cfg: CaptureConfig::default(),
            plan: None,
            detector: Detector::new(Duration::from_secs(60), PICTURE_HOLD, now),
            stop_reason: StopReason::User,
            keep: None,
            status: String::new(),
            error: None,
            events: vec![],
            test_inputs: None,
        }
    }

    fn run_capture(&mut self, cfg: &CaptureConfig, out: Option<&std::path::Path>, max_s: Option<u64>) -> Result<(), String> {
        let capture = self.capture.as_mut().ok_or_else(|| "no capture".to_string())?;
        match self.test_inputs.clone() {
            Some(inputs) => capture.run_with_inputs(inputs, out, max_s, &cfg.encoding, &cfg.tags),
            None => capture.run(cfg, out, max_s),
        }
    }

    /// What happened since the last call, oldest first.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    // ------------------------------------------------------------------ control
    /// Show the live picture from `cfg` (stopping anything that was running).
    pub fn preview(&mut self, cfg: CaptureConfig) {
        if !cfg.is_complete() && self.test_inputs.is_none() {
            self.status = tr("No inputs configured: File > Capture settings").to_string();
            return;
        }
        self.cfg = cfg.clone();
        match self.run_capture(&cfg, None, None) {
            Ok(()) => self.status = tr("Preview active").to_string(),
            Err(e) => self.status = e,
        }
    }

    /// Start a new recording into `path`.
    pub fn start(&mut self, path: PathBuf, tags: Tags, plan: Plan) {
        if self.state != RecState::Idle {
            return;
        }
        self.final_path = path;
        self.tags = tags;
        self.segments.clear();
        self.acc = Duration::ZERO;
        self.counter_zero = Duration::ZERO;
        self.size_bytes = 0;
        self.stop_reason = StopReason::User;
        self.keep = None;
        self.plan = Some(plan);
        self.events.push(Event::RecordingStarted { file: self.final_path.clone() });
        self.record_segment();
    }

    pub fn resume(&mut self, plan: Plan) {
        if self.state != RecState::Paused {
            return;
        }
        self.plan = Some(plan);
        self.record_segment();
    }

    fn record_segment(&mut self) {
        let Some(plan) = self.plan.clone() else { return };
        let remaining = plan.limit.as_secs().saturating_sub(self.acc.as_secs());
        if remaining == 0 {
            self.stop_because(StopReason::TimeLimit, None);
            return;
        }
        let seg = recorder::segment_path(&self.final_path, self.segments.len() + 1);
        self.segments.push(seg.clone());
        self.state = RecState::Recording;
        let now = Instant::now();
        self.seg_start = Some(now);
        // the picture is unknown again: a blue screen counts from now, not from before the recording
        self.detector = Detector::new(plan.tape_end.hold, PICTURE_HOLD, now);
        let mut cfg = plan.cfg.clone();
        cfg.tags = self.tags.clone();
        self.cfg = plan.cfg;
        if let Err(e) = self.run_capture(&cfg, Some(&seg), Some(remaining)) {
            self.error = Some(e);
        }
        self.status = tr("Recording…").to_string();
    }

    /// Close the current segment: stop ffmpeg and add its time to the clock.
    fn close_segment(&mut self) {
        if let Some(c) = self.capture.as_mut() {
            c.stop();
        }
        if let Some(s) = self.seg_start.take() {
            self.acc += s.elapsed();
        }
    }

    pub fn pause(&mut self) {
        if self.state != RecState::Recording {
            return;
        }
        self.close_segment();
        self.state = RecState::Paused;
        self.preview(self.cfg.clone());
        self.status = tr("Paused").to_string();
    }

    pub fn stop(&mut self) {
        self.stop_because(StopReason::User, None);
    }

    fn stop_because(&mut self, reason: StopReason, keep: Option<f64>) {
        if matches!(self.state, RecState::Idle | RecState::Finalizing) {
            return;
        }
        if self.state == RecState::Recording {
            self.close_segment();
        }
        self.finalize(reason, keep);
    }

    /// Join the segments into the final file in the background; `poll` picks up the result.
    fn finalize(&mut self, reason: StopReason, keep: Option<f64>) {
        self.state = RecState::Finalizing;
        self.stop_reason = reason;
        self.keep = keep;
        self.status = tr("Joining segments…").to_string();
        let (tx, rx) = channel();
        let (segments, final_path, repaint) = (self.segments.clone(), self.final_path.clone(), self.repaint.clone());
        let tags = self.tags.clone();
        std::thread::spawn(move || {
            let _ = tx.send(recorder::finalize(&segments, &final_path, &tags, keep));
            repaint();
        });
        self.finalizing = Some(rx);
    }

    /// Stop and join right now, waiting for it (when quitting, so no half-joined files are left).
    pub fn stop_now(&mut self) {
        if self.state == RecState::Recording {
            self.close_segment();
        }
        if self.state == RecState::Finalizing {
            if let Some(rx) = self.finalizing.take() {
                if let Ok(result) = rx.recv() {
                    self.finished(result);
                }
            }
        } else if self.state == RecState::Paused || self.state == RecState::Recording {
            let result = recorder::finalize(&self.segments, &self.final_path, &self.tags, None);
            self.finished(result);
        }
    }

    /// The result of joining: report it and go back to the preview.
    fn finished(&mut self, result: Finalized) {
        self.state = RecState::Idle;
        self.size_bytes = std::fs::metadata(&self.final_path).map(|m| m.len()).unwrap_or(self.size_bytes);
        let msg = match result {
            Finalized::NothingRecorded => tr("Nothing was recorded").to_string(),
            Finalized::Saved => {
                self.last_saved = Some(self.final_path.clone());
                self.unseen = self.last_saved.clone();
                let seconds = self.acc.as_secs_f64();
                self.events.push(Event::RecordingSaved {
                    file: self.final_path.clone(),
                    bytes: self.size_bytes,
                    seconds: self.keep.map(|k| k.min(seconds)).unwrap_or(seconds),
                    reason: self.stop_reason,
                });
                // the path is on screen with the size next to it, so there is nothing to repeat
                if self.stop_reason == StopReason::TapeEnd {
                    tr("Saved: the tape had ended").to_string()
                } else {
                    tr("Saved").to_string()
                }
            }
            Finalized::Failed(e) => {
                self.events.push(Event::RecordingError { file: self.final_path.clone(), message: e.clone() });
                e
            }
        };
        self.segments.clear();
        self.preview(self.cfg.clone());
        self.status = msg;
    }

    pub fn shutdown(&mut self) {
        if let Some(c) = self.capture.as_mut() {
            c.shutdown();
        }
    }

    /// Time recorded so far (pauses do not count).
    pub fn elapsed(&self) -> Duration {
        self.elapsed_at(Instant::now())
    }

    /// What the counter on screen says: the time recorded since it was last set to 0.
    pub fn counter(&self) -> Duration {
        self.elapsed().saturating_sub(self.counter_zero)
    }

    /// Set the counter to 0, like the button of a VCR. Only the counter: the recording goes on as it was,
    /// and its maximum duration still counts from its start.
    pub fn reset_counter(&mut self) {
        self.counter_zero = self.elapsed();
    }

    /// Whether the counter was set to 0 in the middle of this recording.
    pub fn counter_was_reset(&self) -> bool {
        !self.counter_zero.is_zero()
    }

    /// Time recorded up to the moment `t` of the current segment.
    fn elapsed_at(&self, t: Instant) -> Duration {
        match (self.state, self.seg_start) {
            (RecState::Recording, Some(s)) => self.acc + t.saturating_duration_since(s),
            _ => self.acc,
        }
    }

    /// While recording with no picture: for how long, out of how long before it counts as the end of the tape.
    pub fn no_picture(&self) -> Option<(Duration, Duration)> {
        let plan = self.plan.as_ref()?;
        if self.state != RecState::Recording || plan.tape_end.action == TapeEndAction::Off {
            return None;
        }
        match self.detector.pending(Instant::now()) {
            Some((Signal::NoPicture, d)) if d >= SHOW_BLANK_AFTER => Some((d, plan.tape_end.hold)),
            _ => None,
        }
    }

    // ------------------------------------------------------------------ per frame
    /// Move everything along: the end of the tape, ffmpeg exiting, the join finishing, the size on disk.
    /// Returns the newest preview frame, if there is one.
    pub fn poll(&mut self) -> Option<Frame> {
        let now = Instant::now();
        let frame = self.capture.as_ref().and_then(|c| c.take_frame());
        let watching = self.plan.as_ref().map(|p| p.tape_end.action != TapeEndAction::Off).unwrap_or(false);
        if self.state == RecState::Recording && watching {
            let seen = frame.as_ref().and_then(|f| self.detector.frame(&f.rgb, f.width, f.height, now));
            if let Some(t) = seen.or_else(|| self.detector.check(now)) {
                self.signal_changed(t);
            }
        }
        // ffmpeg ended on its own (error, or the time limit)
        let exit = self.capture.as_mut().and_then(|c| c.poll_exit());
        if let Some(e) = exit {
            if self.state == RecState::Recording {
                if let Some(s) = self.seg_start.take() {
                    self.acc += s.elapsed();
                }
                let reason = if e.code != 0 {
                    let message = if e.log.is_empty() {
                        trf("ffmpeg exited with code {code}", &[("code", e.code.to_string())])
                    } else {
                        e.log
                    };
                    let last = message.lines().last().unwrap_or("").to_string();
                    self.events.push(Event::RecordingError { file: self.final_path.clone(), message: last });
                    self.error = Some(message);
                    StopReason::Error
                } else {
                    StopReason::TimeLimit
                };
                self.finalize(reason, None);
            } else if self.state != RecState::Finalizing {
                let last = e.log.lines().last().unwrap_or("").to_string();
                self.status = trf("Preview stopped: {err}", &[("err", if last.is_empty() { e.code.to_string() } else { last })]);
            }
        }
        // the segments finished joining
        if let Some(rx) = &self.finalizing {
            if let Ok(result) = rx.try_recv() {
                self.finalizing = None;
                self.finished(result);
            }
        }
        if self.state != RecState::Idle && self.size_polled.elapsed() >= Duration::from_millis(500) {
            self.size_polled = Instant::now();
            self.size_bytes = self.segments.iter().filter_map(|s| std::fs::metadata(s).ok()).map(|m| m.len()).sum();
        }
        frame
    }

    fn signal_changed(&mut self, t: Transition) {
        let Some(action) = self.plan.as_ref().map(|p| p.tape_end.action) else { return };
        match t.to {
            Signal::NoPicture => {
                let at = self.elapsed_at(t.since).as_secs_f64();
                self.events.push(Event::TapeEnded { file: self.final_path.clone(), at });
                match action {
                    TapeEndAction::Stop => self.stop_because(StopReason::TapeEnd, Some(at + TAPE_END_MARGIN)),
                    TapeEndAction::Notify => self.status = tr("The tape seems to have ended (no picture)").to_string(),
                    TapeEndAction::Off => {}
                }
            }
            // A tape began to play. This is where a recording could start on its own.
            Signal::Picture => {}
        }
    }

    /// Tests only: `recorded` already on the clock, and counting.
    #[cfg(test)]
    pub fn fake_recording(&mut self, recorded: Duration) {
        self.acc = recorded;
        self.seg_start = Some(Instant::now());
        self.state = RecState::Recording;
    }

    /// Dev only: look as if a recording were in progress.
    #[cfg(feature = "screenshot")]
    pub fn demo(&mut self, path: PathBuf, seg: PathBuf, recorded: Duration, state: RecState) {
        self.final_path = path;
        self.segments = vec![seg];
        self.acc = recorded;
        self.seg_start = Some(Instant::now());
        self.state = state;
        self.status = tr(if state == RecState::Paused { "Paused" } else { "Recording…" }).to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{need_ffmpeg, stream_duration, temp_dir};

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

    /// A tape that plays for `secs` seconds and then shows a blue screen, like a VCR at the end of a tape.
    fn tape_that_ends(secs: u32) -> Vec<String> {
        let video = format!(
            "testsrc2=size=320x240:rate=25:duration={secs}[a];color=c=0x1020c8:size=320x240:rate=25[b];\
             [a][b]concat=n=2:v=1:a=0,format=yuv422p[out0]"
        );
        ["-re", "-f", "lavfi", "-i", &video, "-re", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]
            .map(String::from)
            .to_vec()
    }

    fn plan(minutes: u64, action: TapeEndAction, hold: u64) -> Plan {
        Plan {
            cfg: CaptureConfig { video: "x".into(), audio: "y".into(), standard: "PAL".into(), ..Default::default() },
            limit: Duration::from_secs(minutes * 60),
            tape_end: TapeEnd { action, hold: Duration::from_secs(hold) },
        }
    }

    fn session(inputs: Vec<String>) -> Session {
        let mut s = Session::new(Arc::new(|| {}), None);
        s.test_inputs = Some(inputs);
        s
    }

    fn wait_ms(s: &mut Session, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            s.poll();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Keep polling until `done` is true, or fail after `secs`. Waiting for the thing itself, not for a
    /// fixed time, keeps these tests steady when the machine is busy running the rest of the suite.
    fn wait_for(s: &mut Session, secs: u64, what: &str, done: impl Fn(&Session) -> bool) {
        let end = Instant::now() + Duration::from_secs(secs);
        while !done(s) {
            assert!(Instant::now() < end, "timed out waiting for {what} (status: {})", s.status);
            s.poll();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn names(events: &[Event]) -> Vec<&'static str> {
        events.iter().map(|e| e.name()).collect()
    }

    #[test]
    fn record_pause_resume_stop_produces_one_file() {
        need_ffmpeg!();
        let d = temp_dir("session");
        let file = d.join("recwind.mp4");
        let mut s = session(fake_inputs());
        s.start(file.clone(), Tags::new(Some("recwind"), Some(crate::meta::now())), plan(240, TapeEndAction::Stop, 60));
        assert_eq!(s.state, RecState::Recording);
        assert_eq!(s.size_bytes, 0, "nothing is shown before the first poll");
        wait_ms(&mut s, 2500);
        wait_for(&mut s, 120, "the size to grow while recording", |s| s.size_bytes > 10_000);
        let first = s.size_bytes;
        s.pause();
        assert_eq!(s.state, RecState::Paused);
        // what matters about the clock: it counted the recording, and it stops while paused
        let at_pause = s.elapsed();
        assert!(at_pause >= Duration::from_secs(2), "elapsed {at_pause:?}");
        wait_ms(&mut s, 800);
        assert_eq!(s.elapsed(), at_pause, "the clock must not run while paused");
        s.resume(plan(240, TapeEndAction::Stop, 60));
        assert_eq!(s.state, RecState::Recording);
        wait_ms(&mut s, 2500);
        wait_for(&mut s, 120, "the size to keep growing after a pause", |s| s.size_bytes > first);
        s.stop();
        assert_eq!(s.state, RecState::Finalizing);
        wait_for(&mut s, 120, "the join", |s| s.state == RecState::Idle);
        assert!(file.exists(), "status: {}", s.status);
        assert_eq!(s.last_saved.as_deref(), Some(file.as_path()));
        let left: Vec<_> =
            std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert_eq!(left, ["recwind.mp4"], "the segments should be gone");
        assert_eq!(s.size_bytes, std::fs::metadata(&file).unwrap().len(), "the size shown ends as the final file size");
        assert_eq!(crate::ffmpeg::read_tag(&file, "title").as_deref(), Some("recwind"));
        let date = crate::ffmpeg::read_tag(&file, "date").expect("the date");
        assert!(date.len() >= 20 && date.as_bytes()[10] == b'T', "{date}");
        // How much was recorded depends on how fast the machine is, so only check that there is video
        // and that audio and video are the same length to within what ffmpeg drops on stop. (The audio
        // gap at the join is checked without real-time recording, in recorder::tests.)
        let (vd, ad) = (stream_duration(&file, "v"), stream_duration(&file, "a"));
        assert!(vd > 0.5 && vd - ad > -0.5 && vd - ad < 3.0, "video {vd} audio {ad}");
        let events = s.take_events();
        assert_eq!(names(&events), ["recording_started", "recording_saved"]);
        assert!(matches!(&events[1], Event::RecordingSaved { reason: StopReason::User, bytes, .. } if *bytes == s.size_bytes));
        s.shutdown();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_time_limit_stops_and_saves() {
        need_ffmpeg!();
        let d = temp_dir("limit-session");
        let mut s = session(fake_inputs());
        // a one-minute limit with 59 s already recorded: only ~1 s is left
        s.start(d.join("lim.mp4"), Tags::default(), plan(1, TapeEndAction::Off, 60));
        s.close_segment();
        s.state = RecState::Paused;
        s.acc = Duration::from_secs(59);
        s.resume(plan(1, TapeEndAction::Off, 60));
        wait_for(&mut s, 120, "the limit", |s| s.state == RecState::Idle);
        assert!(d.join("lim.mp4").exists(), "status: {}", s.status);
        let events = s.take_events();
        assert!(matches!(events.last(), Some(Event::RecordingSaved { reason: StopReason::TimeLimit, .. })), "{events:?}");
        s.shutdown();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn setting_the_counter_to_0_does_not_touch_the_recording() {
        let mut s = session(vec![]);
        s.state = RecState::Paused;
        s.acc = Duration::from_secs(90);
        assert_eq!(s.counter(), Duration::from_secs(90));
        s.reset_counter();
        assert_eq!(s.counter(), Duration::ZERO);
        assert_eq!(s.elapsed(), Duration::from_secs(90), "the time recorded, which the limit uses, is the same");
        s.acc += Duration::from_secs(5);
        assert_eq!(s.counter(), Duration::from_secs(5));
        // a new recording starts from 0 again
        s.state = RecState::Idle;
        s.start("unused.mp4".into(), Tags::default(), plan(0, TapeEndAction::Off, 60));
        assert!(!s.counter_was_reset());
    }

    #[test]
    fn nothing_is_recorded_if_stopped_at_once() {
        need_ffmpeg!();
        let d = temp_dir("none-session");
        let mut s = session(fake_inputs());
        s.start(d.join("none.mp4"), Tags::default(), plan(240, TapeEndAction::Stop, 60));
        s.stop();
        wait_for(&mut s, 120, "the stop", |s| s.state == RecState::Idle);
        // ffmpeg may have written a few frames before it stopped, so a tiny file is fine; an error is not
        let events = s.take_events();
        assert!(!events.iter().any(|e| e.name() == "recording_error"), "{events:?}");
        s.shutdown();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_end_of_the_tape_stops_and_cuts_the_blue_screen() {
        need_ffmpeg!();
        let d = temp_dir("tape-end");
        let file = d.join("tape.mp4");
        let mut s = session(tape_that_ends(3));
        s.start(file.clone(), Tags::default(), plan(240, TapeEndAction::Stop, 3));
        wait_for(&mut s, 120, "the end of the tape", |s| s.state != RecState::Recording);
        wait_for(&mut s, 120, "the join", |s| s.state == RecState::Idle);
        assert!(file.exists(), "status: {}", s.status);
        let events = s.take_events();
        assert_eq!(names(&events), ["recording_started", "tape_ended", "recording_saved"], "{events:?}");
        // the picture went at 3 s of video; the clock also counts ffmpeg starting up, hence the range
        let Event::TapeEnded { at, .. } = events[1] else { unreachable!() };
        assert!((2.5..6.0).contains(&at), "the tape ended at {at}");
        assert!(matches!(events[2], Event::RecordingSaved { reason: StopReason::TapeEnd, .. }));
        // what is left: the tape and a little of the blue screen, not the 3 s it took to be sure
        let v = stream_duration(&file, "v");
        assert!((v - (at + TAPE_END_MARGIN)).abs() < 1.5 && v < 8.0, "kept {v} s of video, tape ended at {at}");
        assert_eq!(s.status, "Saved: the tape had ended");
        s.shutdown();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn notify_only_keeps_recording() {
        need_ffmpeg!();
        let d = temp_dir("tape-notify");
        let mut s = session(tape_that_ends(2));
        s.start(d.join("tape.mp4"), Tags::default(), plan(240, TapeEndAction::Notify, 2));
        wait_for(&mut s, 120, "the end of the tape", |s| s.events.iter().any(|e| e.name() == "tape_ended"));
        assert_eq!(s.state, RecState::Recording, "only told, still recording");
        s.stop();
        wait_for(&mut s, 120, "the join", |s| s.state == RecState::Idle);
        let events = s.take_events();
        assert!(matches!(events.last(), Some(Event::RecordingSaved { reason: StopReason::User, .. })), "{events:?}");
        s.shutdown();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_tape_end_setting_reads_back() {
        for a in TapeEndAction::ALL {
            assert_eq!(TapeEndAction::from_key(a.key()), a);
        }
        assert_eq!(TapeEndAction::from_key("garbage"), TapeEndAction::Stop);
    }
}
