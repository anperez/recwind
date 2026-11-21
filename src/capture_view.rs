//! The capture screen: live preview, record / pause / stop, destination file.

use crate::audio::AudioOut;
use crate::capture::{Capture, Frame};
use crate::devices::CaptureConfig;
use crate::dialogs::{self, Pick};
use crate::i18n::{tr, trf};
use crate::icons::{icon_button, icon_toggle, RED};
use crate::meta::{self, Tags};
use crate::quality::{Encoding, Quality};
use crate::recorder::{self, Finalized};
use crate::settings::Settings;
use crate::ui;
use eframe::egui::{self, Color32, Context, Key, RichText, TextureHandle, TextureOptions, Ui};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RecState {
    Idle,
    Recording,
    Paused,
    /// The segments are being joined in the background.
    Finalizing,
}

/// Something the app (not this view) has to do.
pub enum Action {
    OpenSettings,
    OpenEditor(PathBuf),
}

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

pub struct CaptureView {
    capture: Option<Capture>,
    pub state: RecState,
    custom_path: Option<PathBuf>,
    pub final_path: PathBuf,
    /// title and date of the recording in progress
    tags: Tags,
    path_text: String,
    segments: Vec<PathBuf>,
    acc: Duration,
    seg_start: Option<Instant>,
    pub last_file: Option<PathBuf>,
    max_min: u32,
    listen: bool,
    volume: f32,
    texture: Option<TextureHandle>,
    pub status: String,
    ask_overwrite: Option<PathBuf>,
    error: Option<String>,
    pick: Option<Pick>,
    pub quit_requested: bool,
    /// size on disk of the recording so far (all its segments), refreshed twice a second
    size_bytes: u64,
    size_polled: Instant,
    repaint: Arc<dyn Fn() + Send + Sync>,
    finalizing: Option<Receiver<Finalized>>,
    /// Tests only: ffmpeg input arguments standing in for the capture card.
    #[cfg(test)]
    pub test_inputs: Option<Vec<String>>,
}

impl CaptureView {
    pub fn new(ctx: &Context, audio: Option<&AudioOut>) -> Self {
        let repaint = repaint_fn(ctx);
        let capture = Capture::new(repaint.clone(), audio.map(|a| (a.shared.clone(), a.rate))).ok();
        CaptureView {
            capture,
            state: RecState::Idle,
            custom_path: None,
            final_path: PathBuf::new(),
            tags: Tags::default(),
            path_text: String::new(),
            segments: vec![],
            acc: Duration::ZERO,
            seg_start: None,
            last_file: None,
            max_min: 240,
            listen: true,
            volume: 0.8,
            texture: None,
            status: String::new(),
            ask_overwrite: None,
            error: None,
            pick: None,
            quit_requested: false,
            size_bytes: 0,
            size_polled: Instant::now(),
            repaint,
            finalizing: None,
            #[cfg(test)]
            test_inputs: None,
        }
    }

    fn run_capture(&mut self, cfg: &CaptureConfig, out: Option<&Path>, max_s: Option<u64>) -> Result<(), String> {
        #[cfg(test)]
        if let Some(inputs) = self.test_inputs.clone() {
            return self.capture.as_mut().ok_or("no capture")?.run_with_inputs(inputs, out, max_s, &cfg.encoding, &cfg.tags);
        }
        self.capture.as_mut().ok_or_else(|| "no capture".to_string())?.run(cfg, out, max_s)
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

    // ------------------------------------------------------------------ control
    pub fn restart_preview(&mut self, settings: &Settings) {
        let cfg = Self::cfg(settings);
        if !cfg.is_complete() {
            self.status = tr("No inputs configured: File > Capture settings").to_string();
            return;
        }
        self.texture = None;
        match self.run_capture(&cfg, None, None) {
            Ok(()) => self.status = tr("Preview active").to_string(),
            Err(e) => self.status = e,
        }
    }

    fn target_path(&self) -> PathBuf {
        if let Some(p) = &self.custom_path {
            return p.clone();
        }
        let name = chrono::Local::now().format("recwind-%Y%m%d-%H%M%S.mp4").to_string();
        temp_dir().join(name)
    }

    fn start_or_resume(&mut self, settings: &Settings) -> Option<Action> {
        if !Self::cfg(settings).is_complete() {
            return Some(Action::OpenSettings);
        }
        if self.state == RecState::Idle {
            let path = self.target_path();
            if path.exists() {
                self.ask_overwrite = Some(path);
                return None;
            }
            self.begin(path);
        }
        self.record_segment(settings);
        None
    }

    fn begin(&mut self, path: PathBuf) {
        self.path_text = path.display().to_string();
        // a title only if the user chose the file name: the temporary ones are just a timestamp
        let title = self.custom_path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string());
        self.tags = Tags::new(title.as_deref(), Some(meta::now()));
        self.final_path = path;
        self.segments.clear();
        self.acc = Duration::ZERO;
        self.size_bytes = 0;
    }

    fn record_segment(&mut self, settings: &Settings) {
        let remaining = (self.max_min as u64 * 60).saturating_sub(self.acc.as_secs());
        if remaining == 0 {
            self.stop(settings);
            return;
        }
        let seg = recorder::segment_path(&self.final_path, self.segments.len() + 1);
        self.segments.push(seg.clone());
        self.state = RecState::Recording;
        self.seg_start = Some(Instant::now());
        let mut cfg = Self::cfg(settings);
        cfg.tags = self.tags.clone();
        if let Err(e) = self.run_capture(&cfg, Some(&seg), Some(remaining)) {
            self.error = Some(e);
        }
        // the file name is already in the destination box, so the status just says what is happening
        self.status = tr("Recording…").to_string();
    }

    fn end_segment(&mut self) {
        if let Some(c) = self.capture.as_mut() {
            c.stop();
        }
        if let Some(s) = self.seg_start.take() {
            self.acc += s.elapsed();
        }
    }

    fn pause(&mut self, settings: &Settings) {
        if self.state != RecState::Recording {
            return;
        }
        self.end_segment();
        self.state = RecState::Paused;
        self.restart_preview(settings);
        self.status = tr("Paused").to_string();
    }

    pub fn stop(&mut self, _settings: &Settings) {
        if matches!(self.state, RecState::Idle | RecState::Finalizing) {
            return;
        }
        if self.state == RecState::Recording {
            self.end_segment();
        }
        self.finalize();
    }

    /// Join the segments into the final file in the background; `tick` picks up the result.
    fn finalize(&mut self) {
        self.state = RecState::Finalizing;
        self.status = tr("Joining segments…").to_string();
        let (tx, rx) = channel();
        let (segments, final_path, repaint) = (self.segments.clone(), self.final_path.clone(), self.repaint.clone());
        let tags = self.tags.clone();
        std::thread::spawn(move || {
            let _ = tx.send(recorder::finalize(&segments, &final_path, &tags));
            repaint();
        });
        self.finalizing = Some(rx);
    }

    /// The result of joining: report it and go back to the preview.
    fn finished(&mut self, settings: &Settings, result: Finalized) {
        self.state = RecState::Idle;
        let msg = match result {
            Finalized::NothingRecorded => tr("Nothing was recorded").to_string(),
            Finalized::Saved => {
                self.last_file = Some(self.final_path.clone());
                // the path is in the box above and the size next to it, so there is nothing to repeat
                tr("Saved").to_string()
            }
            Finalized::Failed(e) => e,
        };
        self.segments.clear();
        self.size_bytes = std::fs::metadata(&self.final_path).map(|m| m.len()).unwrap_or(self.size_bytes);
        self.restart_preview(settings);
        self.status = msg;
    }

    /// Like `finalize`, but waits for it (used when quitting, so no half-joined files are left).
    fn finalize_now(&mut self, settings: &Settings) {
        let result = recorder::finalize(&self.segments, &self.final_path, &self.tags);
        self.finished(settings, result);
    }

    pub fn shutdown(&mut self) {
        if let Some(c) = self.capture.as_mut() {
            c.shutdown();
        }
    }

    fn elapsed(&self) -> Duration {
        self.acc
            + if self.state == RecState::Recording {
                self.seg_start.map(|s| s.elapsed()).unwrap_or_default()
            } else {
                Duration::ZERO
            }
    }

    // ------------------------------------------------------------------ per frame
    /// Everything that is not drawing: new frames, ffmpeg exiting, dialog results, key presses.
    pub fn tick(&mut self, ctx: &Context, settings: &Settings, audio: Option<&AudioOut>) -> Option<Action> {
        // monitoring volume
        if let Some(a) = audio {
            a.shared.set_volume(if self.listen { self.volume } else { 0.0 });
        }
        // preview frames
        let frame = self.capture.as_ref().and_then(|c| c.take_frame());
        if let Some(f) = frame {
            self.set_frame(ctx, f);
        }
        // ffmpeg ended on its own (error, or the time limit)
        let exit = self.capture.as_mut().and_then(|c| c.poll_exit());
        if let Some(e) = exit {
            if self.state == RecState::Recording {
                if let Some(s) = self.seg_start.take() {
                    self.acc += s.elapsed();
                }
                if e.code != 0 {
                    self.error = Some(if e.log.is_empty() {
                        trf("ffmpeg exited with code {code}", &[("code", e.code.to_string())])
                    } else {
                        e.log
                    });
                }
                self.finalize();
            } else {
                let last = e.log.lines().last().unwrap_or("").to_string();
                self.status = trf("Preview stopped: {err}", &[("err", if last.is_empty() { e.code.to_string() } else { last })]);
            }
        }
        // the segments finished joining
        if let Some(rx) = &self.finalizing {
            if let Ok(result) = rx.try_recv() {
                self.finalizing = None;
                self.finished(settings, result);
            }
        }
        // chosen destination
        if let Some(rx) = &self.pick {
            if let Ok(res) = rx.try_recv() {
                self.pick = None;
                if let Some(mut p) = res {
                    if p.extension().map(|e| !e.eq_ignore_ascii_case("mp4")).unwrap_or(true) {
                        p.set_extension("mp4");
                    }
                    self.path_text = p.display().to_string();
                    self.custom_path = Some(p);
                }
            }
        }
        if self.state == RecState::Recording {
            ctx.request_repaint_after(Duration::from_millis(250)); // keeps the clock moving
        }
        if self.state != RecState::Idle && self.size_polled.elapsed() >= Duration::from_millis(500) {
            self.size_polled = Instant::now();
            self.size_bytes = self.segments.iter().filter_map(|s| std::fs::metadata(s).ok()).map(|m| m.len()).sum();
        }
        self.handle_keys(ctx, settings)
    }

    fn handle_keys(&mut self, ctx: &Context, settings: &Settings) -> Option<Action> {
        if ctx.egui_wants_keyboard_input() || self.ask_overwrite.is_some() || self.error.is_some() || self.quit_requested {
            return None;
        }
        let (r, p, s) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::R),
                i.consume_key(egui::Modifiers::NONE, Key::P),
                i.consume_key(egui::Modifiers::NONE, Key::S),
            )
        });
        if r && self.state != RecState::Recording {
            return self.start_or_resume(settings);
        }
        if p {
            self.pause(settings);
        }
        if s {
            self.stop(settings);
        }
        None
    }

    fn set_frame(&mut self, ctx: &Context, f: Frame) {
        let img = egui::ColorImage::from_rgb([f.width, f.height], &f.rgb);
        match self.texture.as_mut() {
            Some(t) => t.set(img, TextureOptions::LINEAR),
            None => self.texture = Some(ctx.load_texture("capture-preview", img, TextureOptions::LINEAR)),
        }
    }

    // ------------------------------------------------------------------ drawing
    pub fn show(&mut self, ui: &mut Ui, settings: &Settings) -> Option<Action> {
        let mut action = None;
        let ctx = ui.ctx().clone();

        egui::Panel::bottom("capture-controls").show_inside(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let idle = self.state == RecState::Idle;
                let busy = self.state == RecState::Finalizing;
                let rec_tip = format!("{} (R)", tr(if idle { "Record" } else { "Resume" }));
                let rec = icon_button(ui, "record", 28.0, Some(RED), !busy && self.state != RecState::Recording, &rec_tip);
                if self.state == RecState::Recording {
                    // marked as "on", like a lit record button
                    ui.painter().rect_stroke(rec.rect, 6.0, egui::Stroke::new(2.0_f32, RED), egui::StrokeKind::Inside);
                }
                if rec.clicked() {
                    action = self.start_or_resume(settings);
                }
                if icon_button(ui, "pause", 28.0, None, self.state == RecState::Recording, &format!("{} (P)", tr("Pause")))
                    .clicked()
                {
                    self.pause(settings);
                }
                if icon_button(ui, "stop", 28.0, None, !idle && !busy, &format!("{} (S)", tr("Stop"))).clicked() {
                    self.stop(settings);
                }
                let secs = self.elapsed().as_secs();
                let clock = format!("{:02}:{:02}:{:02}", secs / 3600, secs % 3600 / 60, secs % 60);
                let mut t = RichText::new(clock).monospace().size(22.0).strong();
                if self.state == RecState::Recording {
                    t = t.color(RED);
                }
                ui.label(t);
                // "elapsed / limit": it reads as a count towards the maximum
                ui.label(RichText::new("/").size(20.0).color(ui.visuals().text_color().gamma_multiply(0.5)));
                ui.add_enabled(idle, egui::DragValue::new(&mut self.max_min).range(1..=600).suffix(" min"))
                    .on_hover_text(tr("Maximum duration of the recording"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::Slider::new(&mut self.volume, 0.0..=1.0).show_value(false)).on_hover_text(tr("Volume"));
                    if icon_toggle(
                        ui,
                        if self.listen { "volume" } else { "volume-off" },
                        22.0,
                        self.listen,
                        tr("Listen to the audio"),
                    )
                    .clicked()
                    {
                        self.listen = !self.listen;
                    }
                });
            });
            ui.horizontal(|ui| {
                let idle = self.state == RecState::Idle;
                let buttons = 4.0 * (22.0 + 12.0 + ui.spacing().item_spacing.x);
                // The file name with its size right after it: it grows while recording and stays as the final
                // size afterwards. The name is cut short with "…" if it does not fit, never the size.
                let size_text = (self.size_bytes > 0).then(|| ui::format_size(self.size_bytes));
                let size_font = egui::FontId::monospace(16.0);
                let size_width = size_text
                    .as_ref()
                    .map(|s| {
                        ui.painter().layout_no_wrap(s.clone(), size_font.clone(), Color32::WHITE).size().x
                            + ui.spacing().item_spacing.x
                            + 4.0
                    })
                    .unwrap_or(0.0);
                let room = (ui.available_width() - buttons - size_width).max(60.0);
                let (name, name_color) = if self.path_text.is_empty() {
                    (
                        trf(
                            "Temporary file in {dir} (new name for each recording)",
                            &[("dir", temp_dir().display().to_string())],
                        ),
                        ui.visuals().weak_text_color(),
                    )
                } else {
                    (self.path_text.clone(), ui.visuals().text_color())
                };
                let name_width =
                    ui.painter().layout_no_wrap(name.clone(), egui::FontId::proportional(14.5), name_color).size().x.min(room);
                ui.add_sized([name_width + 2.0, 24.0], egui::Label::new(RichText::new(name).color(name_color)).truncate());
                if let Some(s) = size_text {
                    ui.label(RichText::new(s).font(size_font).strong()).on_hover_text(tr("Size of the recording"));
                }
                // push the buttons to the right edge
                ui.add_space((ui.available_width() - buttons).max(0.0));
                if icon_button(ui, "file", 22.0, None, idle, tr("Choose the destination file…")).clicked() {
                    let dir = self.custom_path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).or_else(dirs::video_dir);
                    self.pick = Some(dialogs::save_file(dir, "recwind.mp4".into(), ("MP4", &["mp4"]), repaint_fn(&ctx)));
                }
                if icon_button(ui, "clock", 22.0, None, idle, tr("Use a temporary file")).clicked() {
                    self.custom_path = None;
                    self.path_text.clear();
                }
                if icon_button(ui, "folder", 22.0, None, true, tr("Show the file's folder in the file manager")).clicked() {
                    let dir = if self.path_text.is_empty() {
                        temp_dir()
                    } else {
                        PathBuf::from(&self.path_text).parent().map(Path::to_path_buf).unwrap_or_else(temp_dir)
                    };
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = open::that(dir);
                }
                if icon_button(
                    ui,
                    "film",
                    22.0,
                    None,
                    idle && self.last_file.is_some(),
                    tr("Open the last recording in the editor"),
                )
                .clicked()
                {
                    action = self.last_file.clone().map(Action::OpenEditor);
                }
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show_inside(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
            let on_air = rec_indicator(self.state);
            if let Some(tex) = &self.texture {
                let img = tex.size_vec2();
                let scale = (rect.width() / img.x).min(rect.height() / img.y);
                let dest = egui::Rect::from_center_size(rect.center(), img * scale);
                ui.painter().image(
                    tex.id(),
                    dest,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                // nothing to show yet: say why, and what to do
                let area = egui::Rect::from_center_size(rect.center(), egui::vec2(420.0, 120.0));
                let mut child =
                    ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Center)));
                let grey = Color32::from_gray(170);
                if Self::cfg(settings).is_complete() {
                    child.label(RichText::new(tr("Waiting for video from the capture card…")).color(grey).size(16.0));
                } else {
                    child.label(RichText::new(tr("No capture card selected yet.")).color(grey).size(16.0));
                    child.add_space(6.0);
                    if ui::primary_button(&mut child, tr("Choose capture card…"), true).clicked() {
                        action = Some(Action::OpenSettings);
                    }
                }
            }
            // While recording the picture gets a red frame and a REC badge; amber when paused
            if let Some(color) = on_air {
                let now = ui.input(|i| i.time);
                paint_rec_overlay(ui, rect, self.state, color, now);
            }
        });

        if self.state == RecState::Finalizing {
            ui::dialog(&ctx, "joining", tr("Joining segments…"), 340.0, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui::note(ui, tr("This can take a while after a long recording."));
                });
            });
        }
        self.modals(&ctx, settings);
        action
    }

    fn modals(&mut self, ctx: &Context, settings: &Settings) {
        if let Some(path) = self.ask_overwrite.clone() {
            let answer = ui::dialog(ctx, "overwrite", tr("Overwrite"), 460.0, |ui| {
                ui.label(trf("{path} already exists. Overwrite?", &[("path", path.display().to_string())]));
                ui::button_row(ui, tr("Cancel"), tr("Overwrite"), true)
            });
            match answer {
                Some(true) => {
                    let _ = std::fs::remove_file(&path);
                    self.ask_overwrite = None;
                    self.begin(path);
                    self.record_segment(settings);
                }
                Some(false) => self.ask_overwrite = None,
                None => {}
            }
        }
        if let Some(msg) = self.error.clone() {
            let done = ui::dialog(ctx, "rec-error", tr("Recording error"), 460.0, |ui| {
                ui.label(msg);
                ui::ok_row(ui, tr("OK"))
            });
            if done {
                self.error = None;
            }
        }
        if self.quit_requested {
            let answer = ui::dialog(ctx, "quit", tr("Quit"), 440.0, |ui| {
                ui.label(tr("A recording is in progress. Stop and quit?"));
                ui::button_row(ui, tr("Cancel"), tr("Stop and quit"), true)
            });
            match answer {
                Some(true) => {
                    if self.state == RecState::Recording {
                        self.end_segment();
                    }
                    if matches!(self.state, RecState::Recording | RecState::Paused) {
                        self.finalize_now(settings);
                    }
                    self.shutdown();
                    self.quit_requested = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Some(false) => self.quit_requested = false,
                None => {}
            }
        }
    }

    /// A close request while recording must ask first. Returns true if it is safe to close now.
    pub fn can_close(&mut self) -> bool {
        match self.state {
            RecState::Idle => true,
            RecState::Finalizing => {
                self.status = tr("Joining segments…").to_string(); // do not interrupt the join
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
pub fn rec_indicator(state: RecState) -> Option<Color32> {
    match state {
        RecState::Recording => Some(RED),
        RecState::Paused => Some(ui::AMBER),
        _ => None,
    }
}

/// A frame around the picture and a badge in its corner: "REC" with a blinking dot, or "Paused".
fn paint_rec_overlay(ui: &Ui, rect: egui::Rect, state: RecState, color: Color32, time: f64) {
    let painter = ui.painter();
    painter.rect_stroke(rect.shrink(1.5), 0.0, egui::Stroke::new(3.0_f32, color), egui::StrokeKind::Inside);
    let text = if state == RecState::Recording { "REC".to_string() } else { tr("Paused").to_uppercase() };
    let galley = painter.layout_no_wrap(text, egui::FontId::proportional(14.0), Color32::WHITE);
    let pill = egui::Rect::from_min_size(rect.min + egui::vec2(16.0, 16.0), egui::vec2(galley.size().x + 38.0, 28.0));
    painter.rect_filled(pill, 14.0, Color32::from_black_alpha(170));
    // the dot blinks while recording (on for 0.8 s of every 1.2 s) and stays on when paused
    let lit = state != RecState::Recording || time % 1.2 < 0.8;
    if lit {
        painter.circle_filled(pill.left_center() + egui::vec2(15.0, 0.0), 5.0, color);
    }
    painter.galley(pill.left_center() + egui::vec2(28.0, -galley.size().y / 2.0), galley, Color32::WHITE);
}

pub fn repaint_fn(ctx: &Context) -> Arc<dyn Fn() + Send + Sync> {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint())
}

#[cfg(feature = "screenshot")]
impl CaptureView {
    /// Dev only: the same, but paused.
    pub fn demo_paused(&mut self) {
        self.demo_recording();
        self.state = RecState::Paused;
        self.status = tr("Paused").to_string();
    }

    /// Dev only: look as if a recording were in progress (a sparse 245 MB file, 1 min 23 s in).
    pub fn demo_recording(&mut self) {
        let path = temp_dir().join("recwind-demo-20261121-153000.mp4");
        let seg = recorder::segment_path(&path, 1);
        if let Ok(f) = std::fs::File::create(&seg) {
            let _ = f.set_len(257_212_416); // sparse: takes no disk space
        }
        self.path_text = path.display().to_string();
        self.final_path = path;
        self.segments = vec![seg];
        self.acc = Duration::from_secs(83);
        self.seg_start = Some(Instant::now());
        self.state = RecState::Recording;
        self.status = tr("Recording…").to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{need_ffmpeg, stream_duration, temp_dir as test_dir};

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

    fn wait_ms(ctx: &Context, v: &mut CaptureView, s: &Settings, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            v.tick(ctx, s, None);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Keep ticking until `done` is true, or fail after `secs`. Waiting for the thing itself, not for a
    /// fixed time, keeps these tests steady when the machine is busy running the rest of the suite.
    fn wait_for(ctx: &Context, v: &mut CaptureView, s: &Settings, secs: u64, what: &str, done: impl Fn(&CaptureView) -> bool) {
        let end = Instant::now() + Duration::from_secs(secs);
        while !done(v) {
            assert!(Instant::now() < end, "timed out waiting for {what} (status: {})", v.status);
            v.tick(ctx, s, None);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn record_pause_resume_stop_produces_one_file() {
        need_ffmpeg!();
        let d = test_dir("view");
        let ctx = Context::default();
        let s = settings();
        let mut v = CaptureView::new(&ctx, None);
        v.test_inputs = Some(fake_inputs());
        v.custom_path = Some(d.join("recwind.mp4"));

        assert_eq!(v.state, RecState::Idle);
        assert!(v.start_or_resume(&s).is_none());
        assert_eq!(v.state, RecState::Recording);
        assert_eq!(v.size_bytes, 0, "nothing is shown before the first poll");
        wait_ms(&ctx, &mut v, &s, 2500);
        wait_for(&ctx, &mut v, &s, 120, "the size to grow while recording", |v| v.size_bytes > 10_000);
        let first = v.size_bytes;
        v.pause(&s);
        assert_eq!(v.state, RecState::Paused);
        // what matters about the clock: it counted the recording, and it stops while paused
        let at_pause = v.elapsed();
        assert!(at_pause >= Duration::from_secs(2), "elapsed {at_pause:?}");
        wait_ms(&ctx, &mut v, &s, 800);
        assert_eq!(v.elapsed(), at_pause, "the clock must not run while paused");
        assert!(v.start_or_resume(&s).is_none(), "resume");
        assert_eq!(v.state, RecState::Recording);
        wait_ms(&ctx, &mut v, &s, 2500);
        wait_for(&ctx, &mut v, &s, 120, "the size to keep growing after a pause", |v| v.size_bytes > first);
        v.stop(&s);
        assert_eq!(v.state, RecState::Finalizing);
        let end = Instant::now() + Duration::from_secs(120);
        while v.state != RecState::Idle && Instant::now() < end {
            v.tick(&ctx, &s, None);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(v.state, RecState::Idle, "status: {}", v.status);
        let file = d.join("recwind.mp4");
        assert!(file.exists(), "status: {}", v.status);
        assert_eq!(v.last_file.as_deref(), Some(file.as_path()));
        let left: Vec<_> =
            std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert_eq!(left, ["recwind.mp4"], "the segments should be gone");
        assert_eq!(v.size_bytes, std::fs::metadata(&file).unwrap().len(), "the size shown ends as the final file size");
        // a file name chosen by the user is the title, and the joined (paused) recording has the date too
        assert_eq!(crate::ffmpeg::read_tag(&file, "title").as_deref(), Some("recwind"));
        let date = crate::ffmpeg::read_tag(&file, "date").expect("the date");
        assert!(date.len() >= 20 && date.as_bytes()[10] == b'T', "{date}");
        // How much was recorded depends on how fast the machine is, so only check that there is video
        // and that audio and video are the same length to within what ffmpeg drops on stop. (The audio
        // gap at the join is checked without real-time recording, in recorder::tests.)
        let (vd, ad) = (stream_duration(&file, "v"), stream_duration(&file, "a"));
        assert!(vd > 0.5 && vd - ad > -0.5 && vd - ad < 3.0, "video {vd} audio {ad}");
        v.shutdown();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_time_limit_stops_and_saves() {
        need_ffmpeg!();
        let d = test_dir("limit-view");
        let ctx = Context::default();
        let s = settings();
        let mut v = CaptureView::new(&ctx, None);
        v.test_inputs = Some(fake_inputs());
        v.custom_path = Some(d.join("lim.mp4"));
        v.max_min = 1;
        // pretend 59 s were already recorded, so only ~1 s of the minute is left
        v.begin(d.join("lim.mp4"));
        v.acc = Duration::from_secs(59);
        v.record_segment(&s);
        let end = Instant::now() + Duration::from_secs(120);
        while v.state != RecState::Idle && Instant::now() < end {
            v.tick(&ctx, &s, None);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(v.state, RecState::Idle, "status: {}", v.status);
        assert!(d.join("lim.mp4").exists(), "status: {}", v.status);
        v.shutdown();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn nothing_is_recorded_if_stopped_at_once() {
        need_ffmpeg!();
        let d = test_dir("none");
        let ctx = Context::default();
        let s = settings();
        let mut v = CaptureView::new(&ctx, None);
        v.test_inputs = Some(fake_inputs());
        v.custom_path = Some(d.join("none.mp4"));
        v.start_or_resume(&s);
        v.stop(&s);
        let end = Instant::now() + Duration::from_secs(120);
        while v.state != RecState::Idle && Instant::now() < end {
            v.tick(&ctx, &s, None);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(v.state, RecState::Idle);
        v.shutdown();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_empty_screen_offers_to_choose_a_capture_card() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::builder().with_step_dt(0.02).with_size(egui::vec2(900.0, 600.0)).build_ui_state(
            |ui, st: &mut (Option<CaptureView>, Settings, Vec<bool>)| {
                let view = st.0.get_or_insert_with(|| CaptureView::new(ui.ctx(), None));
                if let Some(Action::OpenSettings) = view.show(ui, &st.1) {
                    st.2.push(true);
                }
            },
            (None, Settings::default(), vec![]),
        );
        h.run_steps(3);
        assert!(h.query_by_label("No capture card selected yet.").is_some());
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Choose capture card…").click();
        h.run_steps(3);
        assert_eq!(h.state().2, [true], "the button should ask the app to open the settings");
        // with a card chosen, it says it is waiting instead
        h.state_mut().1 = Settings { video: "x".into(), audio: "y".into(), ..Settings::default() };
        h.run_steps(3);
        assert!(h.query_by_label("Waiting for video from the capture card…").is_some());
        assert!(h.query_by_label("Choose capture card…").is_none());
    }

    #[test]
    fn the_recorder_state_has_its_colour() {
        assert_eq!(rec_indicator(RecState::Recording), Some(RED));
        assert_eq!(rec_indicator(RecState::Paused), Some(ui::AMBER));
        assert_eq!(rec_indicator(RecState::Idle), None);
        assert_eq!(rec_indicator(RecState::Finalizing), None);
        assert_ne!(RED, ui::AMBER, "recording and paused must look different");
    }

    #[test]
    fn the_size_sits_with_the_file_and_the_time_reads_as_elapsed_of_limit() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::builder().with_step_dt(0.02).with_size(egui::vec2(900.0, 600.0)).build_ui_state(
            |ui, st: &mut (Option<CaptureView>, Settings)| {
                let view = st.0.get_or_insert_with(|| CaptureView::new(ui.ctx(), None));
                view.show(ui, &st.1);
            },
            (None, Settings { video: "x".into(), audio: "y".into(), ..Settings::default() }),
        );
        h.run_steps(5);
        assert!(h.query_by_label("/").is_some(), "a slash between the elapsed time and the limit");
        assert!(h.query_by_label("245 MB").is_none(), "no size before there is a recording");
        {
            let v = h.state_mut().0.as_mut().unwrap();
            v.size_bytes = 257_212_416;
            v.path_text = "/var/tmp/recwind-20261121-120000.mp4".into();
        }
        h.run_steps(5);
        let size = h.get_by_label("245 MB");
        // it is in the file row, below the clock row, not next to the clock
        let clock = h.get_by_label("00:00:00");
        assert!(size.rect().top() > clock.rect().bottom(), "size {:?} should be below the clock {:?}", size.rect(), clock.rect());
    }

    #[test]
    fn only_a_chosen_file_name_becomes_the_title() {
        let ctx = Context::default();
        let mut v = CaptureView::new(&ctx, None);
        v.custom_path = None;
        v.begin(temp_dir().join("recwind-20261121-153000.mp4"));
        assert_eq!(v.tags.title, None, "a temporary file is just a timestamp");
        assert!(v.tags.date.is_some(), "but it has a date");
        v.custom_path = Some(PathBuf::from("/videos/Holidays 1994.mp4"));
        v.begin(PathBuf::from("/videos/Holidays 1994.mp4"));
        assert_eq!(v.tags.title.as_deref(), Some("Holidays 1994"));
    }
}
