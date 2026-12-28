//! The capture screen: live preview, record / pause / stop, destination file.

use crate::app::{on_click, App, Cx, FieldId};
use crate::audio::AudioOut;
use crate::capture::Frame;
use crate::devices::CaptureConfig;
use crate::events::{self, Event, Hooks};
use crate::i18n::{tr, trf};
use crate::icons::icon;
use crate::meta::{self, Tags};
use crate::quality::{Encoding, Quality};
pub use crate::session::RecState;
use crate::session::{Plan, Session, TapeEnd, TapeEndAction};
use crate::settings::Settings;
use crate::ui::{self, Theme};
use gpui::{div, prelude::*, px, AnyElement, FontWeight, Hsla, SharedString, Window};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

pub type Repaint = Arc<dyn Fn() + Send + Sync>;

/// The maximum duration of a recording, in minutes.
const MINUTES: std::ops::RangeInclusive<u32> = 1..=600;

/// Where temporary recordings go. `/tmp` is usually RAM (tmpfs) and a 4 h recording is ~12 GB.
pub fn temp_dir() -> PathBuf {
    // In a Flatpak /var/tmp is private to the app: the user could not find the recording.
    if std::env::var_os("FLATPAK_ID").is_some() {
        if let Some(v) = dirs::video_dir() {
            return v.join("Recwind");
        }
    }
    if cfg!(target_os = "linux") {
        let p = PathBuf::from("/var/tmp");
        if p.is_dir() && std::fs::metadata(&p).map(|m| !m.permissions().readonly()).unwrap_or(false) {
            return p;
        }
    }
    std::env::temp_dir()
}

/// Where the notifications and hooks of `settings` send events.
pub fn hooks(settings: &Settings) -> Hooks {
    Hooks { desktop: settings.notify_desktop, command: settings.hook_command.clone(), url: settings.hook_url.clone() }
}

pub struct CaptureView {
    /// the recording itself; this view only drives and draws it
    pub session: Session,
    custom_path: Option<PathBuf>,
    path_text: String,
    max_min: u32,
    pub listen: bool,
    pub volume: f32,
    pub ask_overwrite: Option<PathBuf>,
    pub quit_requested: bool,
    /// failures of the notifications and hooks, which run in the background
    hook_errors: (Sender<String>, Receiver<String>),
    /// the events sent so far (tests look at them instead of sending anything)
    sent: Vec<Event>,
}

impl CaptureView {
    pub fn new(repaint: Repaint, audio: Option<&AudioOut>) -> Self {
        CaptureView {
            session: Session::new(repaint, audio.map(|a| (a.shared.clone(), a.rate))),
            custom_path: None,
            path_text: String::new(),
            max_min: 240,
            listen: true,
            volume: 0.8,
            ask_overwrite: None,
            quit_requested: false,
            hook_errors: channel(),
            sent: vec![],
        }
    }

    pub fn state(&self) -> RecState {
        self.session.state
    }

    pub fn status(&self) -> &str {
        &self.session.status
    }

    pub fn last_file(&self) -> Option<&PathBuf> {
        self.session.last_saved.as_ref()
    }

    fn cfg(settings: &Settings) -> CaptureConfig {
        // Settings never save unreadable custom options, so falling back to High here is only a safety net
        let encoding = Encoding::from_settings(Quality::from_key(&settings.quality), &settings.custom_args).unwrap_or_default();
        CaptureConfig {
            video: settings.video.clone(),
            audio: settings.audio.clone(),
            standard: settings.standard.clone(),
            encoding,
            tags: Default::default(),
        }
    }

    fn plan(&self, settings: &Settings) -> Plan {
        Plan {
            cfg: Self::cfg(settings),
            limit: Duration::from_secs(self.max_min as u64 * 60),
            tape_end: TapeEnd {
                action: TapeEndAction::from_key(&settings.tape_end),
                hold: Duration::from_secs(settings.tape_end_seconds as u64),
            },
        }
    }

    // ------------------------------------------------------------------ control
    pub fn restart_preview(&mut self, settings: &Settings) {
        self.session.preview(Self::cfg(settings));
    }

    fn target_path(&self) -> PathBuf {
        if let Some(p) = &self.custom_path {
            return p.clone();
        }
        let name = chrono::Local::now().format("recwind-%Y%m%d-%H%M%S.mp4").to_string();
        temp_dir().join(name)
    }

    /// Returns false if there is no capture card chosen yet.
    pub fn start_or_resume(&mut self, settings: &Settings) -> bool {
        if !Self::cfg(settings).is_complete() {
            return false;
        }
        match self.session.state {
            RecState::Idle => {
                let path = self.target_path();
                if path.exists() {
                    self.ask_overwrite = Some(path);
                    return true;
                }
                self.begin(path, settings);
            }
            RecState::Paused => self.session.resume(self.plan(settings)),
            _ => {}
        }
        true
    }

    /// The tags of a new recording: a title only if the user chose the file name (the temporary ones are
    /// just a timestamp), and the date.
    fn new_tags(&self) -> Tags {
        let title = self.custom_path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string());
        Tags::new(title.as_deref(), Some(meta::now()))
    }

    fn begin(&mut self, path: PathBuf, settings: &Settings) {
        self.path_text = path.display().to_string();
        let tags = self.new_tags();
        self.session.start(path, tags, self.plan(settings));
    }

    pub fn shutdown(&mut self) {
        self.session.shutdown();
    }

    /// The answer to "already exists, overwrite?".
    pub fn answer_overwrite(&mut self, yes: bool, settings: &Settings) {
        if let (Some(path), true) = (self.ask_overwrite.take(), yes) {
            let _ = std::fs::remove_file(&path);
            self.begin(path, settings);
        }
    }

    /// The user chose where to record.
    pub fn set_destination(&mut self, mut path: PathBuf) {
        if path.extension().map(|e| !e.eq_ignore_ascii_case("mp4")).unwrap_or(true) {
            path.set_extension("mp4");
        }
        self.path_text = path.display().to_string();
        self.custom_path = Some(path);
    }

    fn use_temporary_file(&mut self) {
        self.custom_path = None;
        self.path_text.clear();
    }

    /// What was typed in the box of the maximum duration.
    pub fn set_max_minutes(&mut self, text: &str) {
        if let Ok(n) = text.trim().parse::<u32>() {
            self.max_min = n.clamp(*MINUTES.start(), *MINUTES.end());
        }
    }

    // ------------------------------------------------------------------ regularly
    /// Everything that is not drawing: new frames, the recording moving along, its events. Returns the
    /// newest frame of the preview, if there is one.
    pub fn tick(&mut self, settings: &Settings, audio: Option<&AudioOut>) -> Option<Frame> {
        // monitoring volume
        if let Some(a) = audio {
            a.shared.set_volume(if self.listen { self.volume } else { 0.0 });
        }
        let frame = self.session.poll();
        for event in self.session.take_events() {
            self.send(&event, settings);
        }
        if let Ok(e) = self.hook_errors.1.try_recv() {
            self.session.status = e;
        }
        frame
    }

    /// Tell the outside world (notifications, hooks). Tests only keep the events.
    fn send(&mut self, event: &Event, settings: &Settings) {
        if !cfg!(test) {
            events::send(event, &hooks(settings), &self.hook_errors.0);
        }
        self.sent.push(event.clone());
    }

    /// A close request while recording must ask first. Returns true if it is safe to close now.
    pub fn can_close(&mut self) -> bool {
        match self.session.state {
            RecState::Idle => true,
            RecState::Finalizing => {
                self.session.status = tr("Joining segments…").to_string(); // do not interrupt the join
                false
            }
            _ => {
                self.quit_requested = true;
                false
            }
        }
    }
}

/// The colour that says what the recorder is doing: red while recording, amber while paused.
pub fn rec_indicator(state: RecState) -> Option<Hsla> {
    match state {
        RecState::Recording => Some(ui::red()),
        RecState::Paused => Some(ui::amber()),
        _ => None,
    }
}

/// `00:01:05`
fn clock_text(d: Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// `1:05`, rounded up so a countdown never shows 0:00 before it is over.
fn short_clock(d: Duration) -> String {
    let s = d.as_secs() + u64::from(d.subsec_nanos() > 0);
    format!("{}:{:02}", s / 60, s % 60)
}

// -------------------------------------------------------------------------------------------- drawing

pub fn render(app: &mut App, t: &Theme, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let controls = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(4.))
        .px(px(10.))
        .py(px(6.))
        .child(recorder_row(app, t, window, cx))
        .child(file_row(app, t, cx));
    div().flex().flex_col().flex_1().min_h_0().child(preview(app, cx)).child(controls).into_any_element()
}

/// The live picture, and on top of it what the recorder is doing.
fn preview(app: &App, cx: &mut Cx) -> impl IntoElement {
    let session = &app.capture.session;
    let image = app.preview.image();
    let nothing = image.is_none().then(|| {
        let grey = gpui::opaque_grey(0.67, 1.0);
        let column = div().absolute().inset_0().flex().flex_col().items_center().justify_center().gap(px(12.));
        let column = column.text_size(px(16.)).text_color(grey);
        // nothing to show yet: say why, and what to do
        if CaptureView::cfg(&app.settings).is_complete() {
            column.child(tr("Waiting for video from the capture card…"))
        } else {
            let choose = on_click(cx, |app, cx| app.open_settings(cx));
            column.child(tr("No capture card selected yet.")).child(ui::primary_button(tr("Choose capture card…"), true, choose))
        }
    });
    let pill = || {
        let pill = div().absolute().left(px(16.)).h(px(28.)).px(px(12.)).flex().items_center().gap(px(8.));
        pill.rounded_full().bg(ui::shade(0.67)).text_size(px(14.)).text_color(ui::white())
    };
    // While recording the picture gets a red frame and a REC badge; amber when paused
    let on_air = rec_indicator(session.state).map(|color| {
        let recording = session.state == RecState::Recording;
        // the dot blinks while recording (on for 0.8 s of every 1.2 s) and stays on when paused
        let lit = !recording || session.elapsed().as_secs_f64() % 1.2 < 0.8;
        let text: SharedString = if recording { "REC".into() } else { tr("Paused").to_uppercase().into() };
        let dot = div().size(px(10.)).rounded_full().when(lit, |d| d.bg(color));
        div().absolute().inset_0().border_3().border_color(color).child(pill().top(px(13.)).child(dot).child(text))
    });
    // a blue screen while recording: say so, and when it will count as the end of the tape
    let notice = session.no_picture().map(|(blank, hold)| {
        let text = if TapeEndAction::from_key(&app.settings.tape_end) == TapeEndAction::Stop {
            trf("No picture: stopping in {time}", &[("time", short_clock(hold.saturating_sub(blank)))])
        } else {
            trf("No picture for {time}", &[("time", short_clock(blank))])
        };
        pill().bottom(px(16.)).text_color(ui::amber()).child(text)
    });
    div().relative().flex_1().min_h_0().child(ui::picture(image)).children(nothing).children(on_air).children(notice)
}

fn recorder_row(app: &mut App, t: &Theme, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
    let state = app.capture.state();
    let (idle, recording, busy) = (state == RecState::Idle, state == RecState::Recording, state == RecState::Finalizing);
    let record = ui::icon_button(
        "record",
        28.,
        Some(ui::red()),
        !busy && !recording,
        format!("{} (R)", tr(if idle { "Record" } else { "Resume" })),
        t,
        on_click(cx, |app, cx| app.record(cx)),
    )
    // marked as "on", like a lit record button
    .when(recording, |d| d.border_2().border_color(ui::red()));
    let pause = on_click(cx, |app, _| app.capture.session.pause());
    let stop = on_click(cx, |app, _| app.capture.session.stop());
    let session = &app.capture.session;
    let clock = clock_text(session.counter());
    let can_reset = !busy && session.counter() >= Duration::from_secs(1);
    let reset = on_click(cx, |app, _| app.capture.session.reset_counter());
    // after setting the counter to 0 in the middle of a recording, the limit still counts the whole of it
    let total = (!idle && session.counter_was_reset()).then(|| {
        let text = trf("total {time}", &[("time", clock_text(session.elapsed()))]);
        div().debug_selector(|| "total".into()).text_size(px(13.)).text_color(t.weak).child(text)
    });
    let minutes = app.capture.max_min.to_string();
    let limit = if idle {
        div().w(px(56.)).child(app.field(FieldId::MaxMinutes, &minutes, "", false, window, cx))
    } else {
        div().child(minutes)
    };
    let listen = app.capture.listen;
    ui::row()
        .child(record)
        .child(ui::icon_button("pause", 28., None, recording, format!("{} (P)", tr("Pause")), t, pause))
        .child(ui::icon_button("stop", 28., None, !idle && !busy, format!("{} (S)", tr("Stop")), t, stop))
        .child(
            div()
                .debug_selector(|| "clock".into())
                .font_family(ui::MONO)
                .text_size(px(21.))
                .font_weight(FontWeight::BOLD)
                .when(recording, |d| d.text_color(ui::red()))
                .child(clock),
        )
        .child(ui::icon_button("refresh", 18., None, can_reset, tr("Set the counter to 0"), t, reset))
        .children(total)
        // "elapsed / limit": it reads as a count towards the maximum
        .child(div().text_size(px(20.)).text_color(t.weak).child("/"))
        .child(
            ui::row()
                .id("max-minutes")
                .gap(px(6.))
                .tooltip(ui::tooltip(tr("Maximum duration of the recording")))
                .child(limit)
                .child("min"),
        )
        .child(div().flex_1())
        .child(
            ui::icon_button(
                if listen { "volume" } else { "volume-off" },
                22.,
                None,
                true,
                tr("Listen to the audio"),
                t,
                on_click(cx, |app, _| app.capture.listen = !app.capture.listen),
            )
            .when(listen, |d| d.border_1().border_color(t.border)),
        )
        .child(volume_slider(app, t, cx))
}

fn volume_slider(app: &App, t: &Theme, cx: &mut Cx) -> impl IntoElement {
    let volume = app.capture.volume;
    let knob = 14.0;
    div()
        .id("volume")
        .relative()
        .flex_none()
        .w(px(110.))
        .h(px(22.))
        .tooltip(ui::tooltip(tr("Volume")))
        .child(div().absolute().top(px(9.)).left_0().w_full().h(px(4.)).rounded_full().bg(t.button))
        .child(div().absolute().top(px(9.)).left_0().w(gpui::relative(volume)).h(px(4.)).rounded_full().bg(ui::accent()))
        .child(
            div().absolute().top(px((22. - knob) / 2.)).left(px((110. - knob) * volume)).size(px(knob)).rounded_full().bg(t.text),
        )
        .child(app.drag_area("volume", cx, |app, fraction| app.capture.volume = fraction))
}

fn file_row(app: &App, t: &Theme, cx: &mut Cx) -> impl IntoElement {
    let v = &app.capture;
    let idle = v.state() == RecState::Idle;
    let (name, color) = if v.path_text.is_empty() {
        let dir = temp_dir().display().to_string();
        (trf("Temporary file in {dir} (new name for each recording)", &[("dir", dir)]), t.weak)
    } else {
        (v.path_text.clone(), t.text)
    };
    // The file name with its size right after it: it grows while recording and stays as the final size
    // afterwards. The name is cut short with "…" if it does not fit, never the size.
    let size = (v.session.size_bytes > 0).then(|| {
        div()
            .id("size")
            .debug_selector(|| "size".into())
            .flex_none()
            .font_family(ui::MONO)
            .font_weight(FontWeight::BOLD)
            .tooltip(ui::tooltip(tr("Size of the recording")))
            .child(ui::format_size(v.session.size_bytes))
    });
    let temporary = on_click(cx, |app, _| app.capture.use_temporary_file());
    let edit_last = on_click(cx, |app, cx| {
        if let Some(p) = app.capture.last_file().cloned() {
            app.open_editor(p, cx);
        }
    });
    let button = |name, enabled, tip: &'static str| (name, enabled, tr(tip));
    let choose = button("file", idle, "Choose the destination file…");
    let clock = button("clock", idle, "Use a temporary file");
    let folder = button("folder", true, "Show the file's folder in the file manager");
    let film = button("film", idle && v.last_file().is_some(), "Open the last recording in the editor");
    ui::row()
        .gap(px(4.))
        .child(div().min_w_0().truncate().text_color(color).child(name))
        .children(size.map(|s| s.ml(px(6.))))
        .child(div().flex_1())
        .child(ui::icon_button(choose.0, 22., None, choose.1, choose.2, t, on_click(cx, |app, cx| app.choose_destination(cx))))
        .child(ui::icon_button(clock.0, 22., None, clock.1, clock.2, t, temporary))
        .child(ui::icon_button(folder.0, 22., None, folder.1, folder.2, t, on_click(cx, |app, _| app.capture.show_folder())))
        .child(ui::icon_button(film.0, 22., None, film.1, film.2, t, edit_last))
}

impl CaptureView {
    /// Where the "choose the destination" dialog starts.
    pub fn destination_dir(&self) -> PathBuf {
        let chosen = self.custom_path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
        chosen.or_else(dirs::video_dir).unwrap_or_else(temp_dir)
    }

    fn show_folder(&self) {
        let dir = if self.path_text.is_empty() {
            temp_dir()
        } else {
            Path::new(&self.path_text).parent().map(Path::to_path_buf).unwrap_or_else(temp_dir)
        };
        let _ = std::fs::create_dir_all(&dir);
        let _ = open::that(dir);
    }
}

/// Shown while the segments of a recording are being joined.
pub fn joining_dialog(t: &Theme) -> AnyElement {
    let text = ui::note(tr("This can take a while after a long recording."), t);
    let content = ui::row().child(icon("clock", 20., t.weak)).child(text).into_any_element();
    ui::dialog(tr("Joining segments…"), 380., t, [content])
}

#[cfg(feature = "screenshot")]
impl CaptureView {
    /// Dev only: the same, but paused.
    pub fn demo_paused(&mut self) {
        self.demo(RecState::Paused);
    }

    /// Dev only: look as if a recording were in progress (a sparse 245 MB file, 1 min 23 s in).
    pub fn demo_recording(&mut self) {
        self.demo(RecState::Recording);
    }

    fn demo(&mut self, state: RecState) {
        let path = temp_dir().join("recwind-demo-20261121-153000.mp4");
        let seg = crate::recorder::segment_path(&path, 1);
        if let Ok(f) = std::fs::File::create(&seg) {
            let _ = f.set_len(257_212_416); // sparse: takes no disk space
        }
        self.path_text = path.display().to_string();
        self.session.demo(path, seg, Duration::from_secs(83), state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{need_ffmpeg, temp_dir as test_dir};
    use std::time::Instant;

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

    fn settings() -> Settings {
        Settings { video: "x".into(), audio: "y".into(), standard: "PAL".into(), language: "en".into(), ..Settings::default() }
    }

    /// Keep ticking until `done` is true, or fail after `secs`.
    fn wait_for(v: &mut CaptureView, s: &Settings, secs: u64, what: &str, done: impl Fn(&CaptureView) -> bool) {
        let end = Instant::now() + Duration::from_secs(secs);
        while !done(v) {
            assert!(Instant::now() < end, "timed out waiting for {what} (status: {})", v.status());
            v.tick(s, None);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn recording_from_the_screen_saves_the_file_and_sends_the_events() {
        need_ffmpeg!();
        let d = test_dir("view");
        let s = settings();
        let mut v = CaptureView::new(Arc::new(|| {}), None);
        v.session.test_inputs = Some(fake_inputs());
        v.custom_path = Some(d.join("recwind.mp4"));
        assert!(v.start_or_resume(&s));
        assert_eq!(v.state(), RecState::Recording);
        wait_for(&mut v, &s, 120, "some recording", |v| v.session.size_bytes > 10_000);
        v.session.stop();
        wait_for(&mut v, &s, 120, "the join", |v| v.state() == RecState::Idle);
        let file = d.join("recwind.mp4");
        assert_eq!(v.last_file(), Some(&file), "status: {}", v.status());
        let names: Vec<_> = v.sent.iter().map(|e| e.name()).collect();
        assert_eq!(names, ["recording_started", "recording_saved"]);
        // a file name chosen by the user is the title
        assert_eq!(crate::ffmpeg::read_tag(&file, "title").as_deref(), Some("recwind"));
        // the same file again asks before overwriting it
        assert!(v.start_or_resume(&s));
        assert_eq!(v.ask_overwrite.as_ref(), Some(&file));
        assert_eq!(v.state(), RecState::Idle);
        v.shutdown();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_settings_make_the_plan() {
        let v = CaptureView::new(Arc::new(|| {}), None);
        let s = Settings { tape_end: "notify".into(), tape_end_seconds: 90, ..settings() };
        let p = v.plan(&s);
        assert_eq!(p.limit, Duration::from_secs(240 * 60));
        assert_eq!(p.tape_end, TapeEnd { action: TapeEndAction::Notify, hold: Duration::from_secs(90) });
        assert_eq!(p.cfg.video, "x");
        let h = hooks(&Settings { hook_url: "http://ntfy.lan/vhs".into(), ..settings() });
        assert_eq!(h, Hooks { desktop: true, command: String::new(), url: "http://ntfy.lan/vhs".into() });
    }

    #[test]
    fn nothing_is_recorded_without_a_capture_card() {
        let mut v = CaptureView::new(Arc::new(|| {}), None);
        assert!(!v.start_or_resume(&Settings::default()), "the app has to open the settings");
        assert_eq!(v.state(), RecState::Idle);
    }

    #[test]
    fn the_maximum_duration_is_kept_within_its_range() {
        let mut v = CaptureView::new(Arc::new(|| {}), None);
        for (typed, minutes) in [("90", 90), ("", 90), ("x", 90), ("0", 1), ("9999", 600)] {
            v.set_max_minutes(typed);
            assert_eq!(v.max_min, minutes, "after typing {typed:?}");
        }
    }

    #[test]
    fn a_chosen_destination_is_always_an_mp4() {
        let mut v = CaptureView::new(Arc::new(|| {}), None);
        v.set_destination("/videos/tape".into());
        assert_eq!(v.target_path(), PathBuf::from("/videos/tape.mp4"));
        v.use_temporary_file();
        assert!(v.target_path().starts_with(temp_dir()));
    }

    #[test]
    fn the_recorder_state_has_its_colour() {
        assert_eq!(rec_indicator(RecState::Recording), Some(ui::red()));
        assert_eq!(rec_indicator(RecState::Paused), Some(ui::amber()));
        assert_eq!(rec_indicator(RecState::Idle), None);
        assert_eq!(rec_indicator(RecState::Finalizing), None);
        assert_ne!(ui::red(), ui::amber(), "recording and paused must look different");
    }

    #[test]
    fn only_a_chosen_file_name_becomes_the_title() {
        let mut v = CaptureView::new(Arc::new(|| {}), None);
        v.custom_path = None;
        let tags = v.new_tags();
        assert_eq!(tags.title, None, "a temporary file is just a timestamp");
        assert!(tags.date.is_some(), "but it has a date");
        v.custom_path = Some(PathBuf::from("/videos/Holidays 1994.mp4"));
        assert_eq!(v.new_tags().title.as_deref(), Some("Holidays 1994"));
    }
}
