//! The editor screen: playback, timeline, cutting and exporting.

use crate::audio::AudioOut;
use crate::capture_view::repaint_fn;
use crate::dialogs::{self, Pick};
use crate::editlist::EditList;
use crate::export::{self, ExportHandle, Job};
use crate::ffmpeg::{probe, MediaInfo};
use crate::i18n::{tr, trf};
use crate::icons::icon_button;
use crate::meta::{self, Tags};
use crate::player::{Player, Thumbs};
use crate::quality::{Encoding, Quality};
use crate::settings::Settings;
use crate::timeline::{self, clip_label, fmt_time, TimelineState, N_THUMBS};
use crate::ui;
use eframe::egui::{self, Color32, Context, Key, Modifiers, RichText, TextureHandle, TextureOptions, Ui};
use std::path::{Path, PathBuf};

const FRAME: f64 = 0.04; // one frame at 25 fps

// ------------------------------------------------------------------------------------ export dialog

struct Row {
    checked: bool,
    name: String,
    duration: f64,
}

pub struct ExportDialog {
    quality: Quality,
    /// the custom ffmpeg options from the settings (offered as "Custom" only if they are usable)
    custom: String,
    rows: Vec<Row>,
    separate: bool,
    file: String,
    /// The last file name made from the clip. While `file` still equals it, `file` follows the clip's
    /// name; as soon as it is anything else (typed, picked) it is the user's.
    auto_file: String,
    dir: String,
    stem: String,
    pick: Option<Pick>,
}

impl ExportDialog {
    fn new(src: &Path, edit: &EditList, quality: Quality, custom: &str) -> Self {
        let dir = src.parent().map(|p| p.display().to_string()).unwrap_or_default();
        let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let custom_ok = Encoding::from_settings(Quality::Custom, custom).is_ok();
        let rows: Vec<Row> = edit
            .clips
            .iter()
            .enumerate()
            .map(|(i, c)| Row { checked: true, name: clip_label(edit, i), duration: c.len() })
            .collect();
        let file = Self::default_file(&dir, &stem, &rows);
        ExportDialog {
            quality: if quality == Quality::Custom && !custom_ok { Quality::High } else { quality },
            custom: custom.to_string(),
            separate: false,
            auto_file: file.clone(),
            file,
            rows,
            dir,
            stem,
            pick: None,
        }
    }

    /// The file to propose: the name of the clip when there is only one (and it has a name), else
    /// `<source>-edited.mp4`.
    fn default_file(dir: &str, stem: &str, rows: &[Row]) -> String {
        let named = match rows {
            [only] => export::safe_filename(&Self::stored_name(0, only.name.trim())),
            _ => String::new(),
        };
        let base = if named.is_empty() { format!("{stem}-{}", tr("edited")) } else { named };
        Path::new(dir).join(format!("{base}.mp4")).display().to_string()
    }

    /// The profiles the user can pick here: Custom only when the settings hold usable options.
    fn qualities(&self) -> Vec<Quality> {
        Quality::ALL
            .into_iter()
            .filter(|q| *q != Quality::Custom || Encoding::from_settings(Quality::Custom, &self.custom).is_ok())
            .collect()
    }

    fn encoding(&self) -> Encoding {
        Encoding::from_settings(self.quality, &self.custom).unwrap_or_default()
    }

    fn is_separate(&self) -> bool {
        self.separate && self.rows.len() > 1
    }

    /// (clip index, name as typed) of the checked clips.
    fn selected(&self) -> Vec<(usize, String)> {
        self.rows.iter().enumerate().filter(|(_, r)| r.checked).map(|(i, r)| (i, r.name.trim().to_string())).collect()
    }

    /// The name to store on the clip: empty if it was left as the default.
    fn stored_name(i: usize, text: &str) -> String {
        if text.is_empty() || text == trf("Clip {n}", &[("n", (i + 1).to_string())]) {
            String::new()
        } else {
            text.to_string()
        }
    }

    fn outputs(&self) -> Vec<PathBuf> {
        let items: Vec<(usize, String)> = self.selected().into_iter().map(|(i, t)| (i, Self::stored_name(i, &t))).collect();
        export::unique_outputs(Path::new(self.dir.trim()), &self.stem, &items)
    }
}

enum DialogResult {
    Open,
    Cancel,
    Ok,
}

fn export_dialog_ui(ctx: &Context, d: &mut ExportDialog) -> DialogResult {
    // with a single clip, the file follows the clip's name until the user chooses a file themselves
    if d.rows.len() == 1 && d.file == d.auto_file {
        d.auto_file = ExportDialog::default_file(&d.dir, &d.stem, &d.rows);
        d.file = d.auto_file.clone();
    }
    let selected = d.selected().len();
    let total = d.rows.len();
    let selected_secs: f64 = d.rows.iter().filter(|r| r.checked).map(|r| r.duration).sum();
    let separate = d.is_separate();
    let preview: Vec<String> = if separate {
        d.outputs().iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).collect()
    } else {
        vec![]
    };

    let answer = ui::dialog(ctx, "export-dialog", tr("Export"), 620.0, |ui| {
        ui::note(ui, tr("Choose the clips to export. You can rename them here."));

        ui.horizontal(|ui| {
            ui::section(ui, tr("Clips"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let summary = trf(
                    "{n} of {total} selected · {dur}",
                    &[("n", selected.to_string()), ("total", total.to_string()), ("dur", fmt_time(selected_secs, false))],
                );
                ui.label(RichText::new(summary).weak().size(13.0));
            });
        });
        // the list sits on a slightly raised surface so the name boxes (darker) read as text fields
        egui::Frame::NONE
            .fill(ui.visuals().widgets.noninteractive.weak_bg_fill)
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().max_height(210.0).show(ui, |ui| {
                    for row in d.rows.iter_mut() {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut row.checked, "");
                            let w = ui.available_width() - 110.0;
                            ui.add_sized(
                                [w, 28.0],
                                egui::TextEdit::singleline(&mut row.name).margin(egui::Margin::symmetric(8, 4)),
                            );
                            // a fixed-width, right-aligned column so the times line up
                            ui.allocate_ui_with_layout(
                                egui::vec2(100.0, 28.0),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(RichText::new(fmt_time(row.duration, true)).monospace().weak());
                                },
                            );
                        });
                    }
                });
            });

        if total > 1 {
            ui::section(ui, tr("Save as"));
            ui.radio_value(&mut d.separate, false, tr("Join the selected clips into one video"));
            ui.radio_value(&mut d.separate, true, tr("One file per clip, named after the clip"));
            if separate && !preview.is_empty() {
                ui::note(ui, &trf("Files: {names}", &[("names", preview.join(", "))]));
            }
        }

        ui::section(ui, tr("Quality"));
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("export-quality").width(180.0).selected_text(ui::quality_label(d.quality)).show_ui(
                ui,
                |ui| {
                    for q in d.qualities() {
                        ui.selectable_value(&mut d.quality, q, ui::quality_label(q));
                    }
                },
            );
            ui::note(ui, ui::quality_hint(d.quality));
        });

        ui::section(ui, tr(if separate { "Folder" } else { "File" }));
        ui.horizontal(|ui| {
            let width = ui.available_width() - 130.0;
            let text = if separate { &mut d.dir } else { &mut d.file };
            ui.add_sized([width, 30.0], egui::TextEdit::singleline(text));
            if ui::icon_text_button(ui, "folder", tr("Browse…"), d.pick.is_none()).clicked() {
                let repaint = repaint_fn(ui.ctx());
                d.pick = Some(if separate {
                    dialogs::pick_folder(Some(PathBuf::from(&d.dir)), repaint)
                } else {
                    let p = PathBuf::from(&d.file);
                    dialogs::save_file(
                        p.parent().map(Path::to_path_buf),
                        p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                        ("MP4", &["mp4"]),
                        repaint,
                    )
                });
            }
        });
        ui.add_space(2.0);
        ui::note(ui, tr("Cuts are exact: the clips are re-encoded with the quality chosen above."));

        ui::button_row(ui, tr("Cancel"), tr("Export"), selected > 0)
    });

    // result of the browse button
    if let Some(rx) = &d.pick {
        if let Ok(res) = rx.try_recv() {
            d.pick = None;
            if let Some(mut p) = res {
                if d.is_separate() {
                    d.dir = p.display().to_string();
                } else {
                    if p.extension().map(|e| !e.eq_ignore_ascii_case("mp4")).unwrap_or(true) {
                        p.set_extension("mp4");
                    }
                    d.file = p.display().to_string();
                }
            }
        }
    }
    match answer {
        Some(true) => DialogResult::Ok,
        Some(false) => DialogResult::Cancel,
        None => DialogResult::Open,
    }
}

enum Export {
    None,
    Dialog(ExportDialog),
    Confirm { jobs: Vec<Job>, existing: Vec<PathBuf> },
    Running(ExportHandle),
    Failed(String),
}

// ------------------------------------------------------------------------------------------ editor

pub struct EditorView {
    pub path: PathBuf,
    pub edit: EditList,
    player: Player,
    tl: TimelineState,
    thumbs: Thumbs,
    texture: Option<TextureHandle>,
    pub status: String,
    export: Export,
    /// the quality profile chosen in the settings, offered by default when exporting
    quality: Quality,
    custom_args: String,
    export_bar: ui::SmoothBar,
    /// when the bar got full, so the full bar can stay on screen for a moment before the dialog closes
    export_done_at: Option<f64>,
}

impl EditorView {
    pub fn open(path: PathBuf, ctx: &Context, audio: Option<&AudioOut>) -> Result<Self, String> {
        let info: MediaInfo = probe(&path)?;
        let repaint = repaint_fn(ctx);
        let player = Player::new(path.clone(), info.clone(), audio.map(|a| (a.shared.clone(), a.rate)), repaint.clone())
            .map_err(|e| e.to_string())?;
        let thumbs = Thumbs::start(path.clone(), &info, N_THUMBS, repaint);
        let mut v = EditorView {
            edit: EditList::new(info.duration),
            tl: TimelineState::new(info.duration),
            texture: None,
            status: tr("Click the timeline to move · drag the yellow edges to trim · double-click a clip to rename it · mouse wheel to zoom").to_string(),
            export: Export::None,
            quality: Quality::High,
            custom_args: String::new(),
            export_bar: ui::SmoothBar::default(),
            export_done_at: None,
            path,
            player,
            thumbs,
        };
        v.player.seek(0.0); // shows the first frame
        Ok(v)
    }

    /// Take the quality choice from the saved settings.
    pub fn set_settings(&mut self, s: &Settings) {
        self.quality = Quality::from_key(&s.quality);
        self.custom_args = s.custom_args.clone();
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.export, Export::Running(_))
    }

    pub fn shutdown(&mut self) {
        self.player.pause();
    }

    fn pos(&self) -> f64 {
        self.player.position()
    }

    // ---------------------------------------------------------------- operations
    fn seek(&mut self, t: f64) {
        self.player.seek(t.clamp(0.0, self.edit.duration));
    }

    fn step(&mut self, dt: f64) {
        self.seek(self.pos() + dt);
    }

    fn toggle_play(&mut self) {
        if self.player.is_playing() {
            self.player.pause();
            return;
        }
        let t = self.pos();
        let last_end = self.edit.clips.last().map(|c| c.end).unwrap_or(0.0);
        if self.edit.clip_index_at(t).is_none() || t >= last_end - 0.05 {
            let to = self.edit.next_start_after(t).unwrap_or_else(|| self.edit.clips[0].start);
            self.player.play(to);
        } else {
            self.player.play(t);
        }
    }

    fn split(&mut self) {
        let t = self.pos();
        if self.edit.split(t) {
            self.tl.selected = self.edit.clip_index_at(t).unwrap_or(0);
        }
    }

    fn delete_clip(&mut self) {
        if self.edit.delete(self.tl.selected) {
            self.tl.clamp_selection(&self.edit);
            let t = self.pos();
            if self.edit.clip_index_at(t).is_none() {
                let to = self.edit.next_start_after(t).unwrap_or_else(|| self.edit.clips.last().map(|c| c.end).unwrap_or(0.0));
                self.seek(to);
            }
        }
    }

    fn keep_only(&mut self) {
        if self.edit.keep_only(self.tl.selected) {
            self.tl.selected = 0;
            let s = self.edit.clips[0].start;
            self.seek(s);
        }
    }

    fn mark_in(&mut self) {
        let t = self.pos();
        self.edit.begin_edit();
        self.edit.set_start(self.tl.selected, t);
        self.edit.end_edit();
    }

    fn mark_out(&mut self) {
        let t = self.pos();
        self.edit.begin_edit();
        self.edit.set_end(self.tl.selected, t);
        self.edit.end_edit();
    }

    fn undo(&mut self) {
        if self.edit.undo() {
            self.tl.clamp_selection(&self.edit);
        }
    }

    fn redo(&mut self) {
        if self.edit.redo() {
            self.tl.clamp_selection(&self.edit);
        }
    }

    // ---------------------------------------------------------------- per frame
    pub fn tick(&mut self, ctx: &Context) {
        self.player.update();
        if let Some(f) = self.player.take_frame() {
            let img = egui::ColorImage::from_rgb([f.width, f.height], &f.rgb);
            match self.texture.as_mut() {
                Some(t) => t.set(img, TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("editor-frame", img, TextureOptions::LINEAR)),
            }
        }
        while let Ok((i, w, h, rgb)) = self.thumbs.rx.try_recv() {
            let img = egui::ColorImage::from_rgb([w, h], &rgb);
            if let Some(slot) = self.tl.thumbs.get_mut(i) {
                *slot = Some(ctx.load_texture(format!("thumb-{i}"), img, TextureOptions::LINEAR));
            }
        }
        // playback skips the parts that were deleted
        if self.player.is_playing() {
            ctx.request_repaint();
            let t = self.pos();
            if self.edit.clip_index_at(t).is_none() {
                match self.edit.next_start_after(t) {
                    Some(n) => self.player.seek(n),
                    None => {
                        self.player.pause();
                        let e = self.edit.clips.last().map(|c| c.end).unwrap_or(0.0);
                        self.player.seek(e);
                    }
                }
            }
            self.tl.follow(self.pos(), self.edit.duration);
        }
        if let Some(e) = self.player.error.take() {
            self.status = trf("Player: {msg}", &[("msg", e)]);
        }
    }

    fn handle_keys(&mut self, ctx: &Context) {
        if ctx.egui_wants_keyboard_input() || !matches!(self.export, Export::None) {
            return;
        }
        let none = Modifiers::NONE;
        let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::Z) || pressed(Modifiers::CTRL, Key::Y) {
            self.redo();
        }
        if pressed(Modifiers::CTRL, Key::Z) {
            self.undo();
        }
        if pressed(Modifiers::CTRL, Key::E) {
            self.open_export();
        }
        if pressed(none, Key::Space) {
            self.toggle_play();
        }
        if pressed(none, Key::S) {
            self.split();
        }
        if pressed(none, Key::Delete) || pressed(none, Key::Backspace) {
            self.delete_clip();
        }
        if pressed(none, Key::I) {
            self.mark_in();
        }
        if pressed(none, Key::O) {
            self.mark_out();
        }
        if pressed(none, Key::F2) {
            self.tl.start_rename(self.tl.selected, &self.edit);
        }
        // The shifted arrows must be checked first: egui ignores Shift when matching a shortcut that
        // does not mention it, so the plain arrows would otherwise swallow Shift+arrow too.
        if pressed(Modifiers::SHIFT, Key::ArrowLeft) {
            self.step(-5.0);
        } else if pressed(none, Key::ArrowLeft) {
            self.step(-FRAME);
        }
        if pressed(Modifiers::SHIFT, Key::ArrowRight) {
            self.step(5.0);
        } else if pressed(none, Key::ArrowRight) {
            self.step(FRAME);
        }
        if pressed(none, Key::Home) {
            self.seek(0.0);
        }
        if pressed(none, Key::End) {
            self.seek(self.edit.duration);
        }
    }

    // ---------------------------------------------------------------- drawing
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.tick(&ctx);
        self.handle_keys(&ctx);

        egui::Panel::bottom("editor-controls").show_inside(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let playing = self.player.is_playing();
                let multi = self.edit.clips.len() > 1;
                if icon_button(
                    ui,
                    if playing { "pause" } else { "play" },
                    26.0,
                    None,
                    true,
                    &format!("{} (Space)", tr("Play / pause")),
                )
                .clicked()
                {
                    self.toggle_play();
                }
                if icon_button(ui, "scissors", 22.0, None, true, &format!("{} (S)", tr("Split the clip at the current position")))
                    .clicked()
                {
                    self.split();
                }
                if icon_button(ui, "trash", 22.0, None, multi, &format!("{} (Delete)", tr("Delete the selected clip"))).clicked()
                {
                    self.delete_clip();
                }
                if icon_button(ui, "crop", 22.0, None, multi, tr("Keep only the selected clip")).clicked() {
                    self.keep_only();
                }
                if icon_button(
                    ui,
                    "pencil",
                    22.0,
                    None,
                    true,
                    &format!("{} (F2)", tr("Rename the selected clip (or double-click it)")),
                )
                .clicked()
                {
                    self.tl.start_rename(self.tl.selected, &self.edit);
                }
                if icon_button(
                    ui,
                    "mark-in",
                    22.0,
                    None,
                    true,
                    &format!("{} (I)", tr("Selected clip starts at the current position")),
                )
                .clicked()
                {
                    self.mark_in();
                }
                if icon_button(
                    ui,
                    "mark-out",
                    22.0,
                    None,
                    true,
                    &format!("{} (O)", tr("Selected clip ends at the current position")),
                )
                .clicked()
                {
                    self.mark_out();
                }
                if icon_button(ui, "undo", 22.0, None, self.edit.can_undo(), &format!("{} (Ctrl+Z)", tr("Undo"))).clicked() {
                    self.undo();
                }
                if icon_button(ui, "redo", 22.0, None, self.edit.can_redo(), &format!("{} (Ctrl+Shift+Z)", tr("Redo"))).clicked()
                {
                    self.redo();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let t = format!("{} / {}", fmt_time(self.pos(), true), fmt_time(self.edit.duration, false));
                    ui.label(RichText::new(t).monospace().size(15.0).strong());
                });
            });
            let pos = self.pos();
            let out = timeline::show(ui, &mut self.tl, &mut self.edit, pos, ui.visuals().text_color());
            if let Some(t) = out.seek {
                self.seek(t);
            }
            if let Some((i, name)) = out.renamed {
                self.edit.rename(i, &name);
            }
            if let Some(v0) = timeline::scrollbar(ui, &self.tl, self.edit.duration) {
                let d = self.edit.duration;
                self.tl.set_view(v0, None, d);
            }
            ui.horizontal(|ui| {
                let n = self.edit.clips.len();
                let mut text =
                    if n == 1 { trf("{n} clip", &[("n", n.to_string())]) } else { trf("{n} clips", &[("n", n.to_string())]) };
                text += " · ";
                text += &trf("result: {total}", &[("total", fmt_time(self.edit.total(), true))]);
                if self.edit.total() < self.edit.duration - 0.01 {
                    text += &trf(" (of {dur})", &[("dur", fmt_time(self.edit.duration, false))]);
                }
                ui.label(text);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let resp = ui::primary_icon_button(ui, "export", tr("Export…"), true);
                    if resp.on_hover_text("Ctrl+E").clicked() {
                        self.open_export();
                    }
                });
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show_inside(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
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
            }
        });

        self.export_ui(&ctx);
    }

    // ---------------------------------------------------------------- exporting
    pub(crate) fn open_export(&mut self) {
        if matches!(self.export, Export::None) {
            self.player.pause();
            self.export = Export::Dialog(ExportDialog::new(&self.path, &self.edit, self.quality, &self.custom_args));
        }
    }

    fn export_ui(&mut self, ctx: &Context) {
        match std::mem::replace(&mut self.export, Export::None) {
            Export::None => {}
            Export::Dialog(mut d) => match export_dialog_ui(ctx, &mut d) {
                DialogResult::Open => self.export = Export::Dialog(d),
                DialogResult::Cancel => {}
                DialogResult::Ok => self.start_export(d, ctx),
            },
            Export::Confirm { jobs, existing } => {
                let answer = ui::dialog(ctx, "export-overwrite", tr("Overwrite"), 520.0, |ui| {
                    let files = existing.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
                    ui.label(trf("Already exists:\n{files}\nOverwrite?", &[("files", files)]));
                    ui::button_row(ui, tr("Cancel"), tr("Overwrite"), true)
                });
                match answer {
                    Some(true) => self.export = Export::Running(export::start(jobs, repaint_fn(ctx))),
                    Some(false) => {}
                    None => self.export = Export::Confirm { jobs, existing },
                }
            }
            Export::Running(h) => {
                let result = h.result();
                if let Some(Err(e)) = &result {
                    self.export_done_at = None;
                    self.status = e.clone();
                    self.export = Export::Failed(e.clone());
                    return;
                }
                // The work is done when the result is in; the bar then glides to 100% before closing.
                let target = if result.is_some() { 1.0 } else { h.progress() };
                let dt = ctx.input(|i| i.stable_dt).min(0.1);
                let shown = self.export_bar.step(target, dt);
                if let (Some(Ok(msg)), true) = (&result, self.export_bar.full()) {
                    // Done. Leave the full bar on screen for a moment, so you see it reach 100%, then close.
                    let now = ctx.input(|i| i.time);
                    let since = *self.export_done_at.get_or_insert(now);
                    if now - since >= 0.25 {
                        self.status = msg.clone();
                        self.export_bar = ui::SmoothBar::default();
                        self.export_done_at = None;
                        return; // closed
                    }
                }
                ui::dialog(ctx, "export-progress", tr("Exporting…"), 400.0, |ui| {
                    // tall enough that the percentage has air above and below it
                    let percent = format!("{}%", (shown * 100.0).round() as u32);
                    ui.add(
                        egui::ProgressBar::new(shown)
                            .desired_height(28.0)
                            .fill(ui::ACCENT)
                            .text(egui::RichText::new(percent).size(14.5).strong().color(egui::Color32::WHITE)),
                    );
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if result.is_none() && ui::secondary_button(ui, tr("Cancel")).clicked() {
                            h.cancel();
                        }
                    });
                });
                // draw at full speed while the bar is moving, otherwise just keep polling
                if self.export_bar.moving(target) {
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                self.export = Export::Running(h);
            }
            Export::Failed(msg) => {
                let close = ui::dialog(ctx, "export-failed", tr("Export"), 480.0, |ui| {
                    ui.label(&msg);
                    ui::ok_row(ui, tr("OK"))
                });
                if !close {
                    self.export = Export::Failed(msg);
                }
            }
        }
    }

    fn start_export(&mut self, d: ExportDialog, ctx: &Context) {
        // names typed in the dialog stay on the clips
        for (i, row) in d.rows.iter().enumerate() {
            self.edit.rename(i, &ExportDialog::stored_name(i, row.name.trim()));
        }
        let enc = d.encoding();
        let chosen = d.selected();
        let clips: Vec<(f64, f64)> = chosen.iter().map(|(i, _)| (self.edit.clips[*i].start, self.edit.clips[*i].end)).collect();
        // The date is the recording's. The title is the clip's name when the video is a single clip; a
        // joined video has none (and must not inherit the source's), and neither has an unnamed clip.
        let date = meta::date_of_file(&self.path);
        let tags_of = |i: usize| Tags::new(Some(self.edit.clips[i].name.as_str()), date.clone());
        let jobs: Vec<Job> = if d.is_separate() {
            let _ = std::fs::create_dir_all(d.dir.trim());
            d.outputs()
                .iter()
                .zip(&chosen)
                .zip(&clips)
                .map(|((o, (i, _)), (s, e))| export::clip_job(&self.path, *s, *e, o, &enc).tagged(&tags_of(*i)))
                .collect()
        } else {
            let out = PathBuf::from(d.file.trim());
            if clips.len() == 1 {
                vec![export::clip_job(&self.path, clips[0].0, clips[0].1, &out, &enc).tagged(&tags_of(chosen[0].0))]
            } else {
                vec![export::joined_job(&self.path, &clips, &out, &enc).tagged(&Tags::new(None, date.clone()))]
            }
        };
        if jobs.iter().any(|j| j.out == self.path) {
            self.export = Export::Failed(tr("The destination cannot be the original file.").to_string());
            return;
        }
        let existing: Vec<PathBuf> = jobs.iter().filter(|j| j.out.exists()).map(|j| j.out.clone()).collect();
        self.export = if existing.is_empty() {
            Export::Running(export::start(jobs, repaint_fn(ctx)))
        } else {
            Export::Confirm { jobs, existing }
        };
    }
}

#[cfg(feature = "screenshot")]
impl EditorView {
    /// Dev only: show the progress dialog at 42%.
    pub fn demo_progress(&mut self) {
        self.export = Export::Running(export::ExportHandle::fake(0.42));
    }

    /// Dev only: a small editing session for screenshots.
    pub fn demo_setup(&mut self) {
        let d = self.edit.duration;
        self.edit.split(d * 0.33);
        self.edit.split(d * 0.66);
        self.edit.rename(0, "Beach");
        self.edit.rename(1, "Skiing trip");
        self.tl.selected = 1;
        self.player.seek(d * 0.45);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{need_ffmpeg, stream_duration, synth, temp_dir};
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use std::time::{Duration, Instant};

    struct Rig {
        path: PathBuf,
        view: Option<EditorView>,
    }

    fn rig(path: PathBuf) -> Harness<'static, Rig> {
        let mut h = Harness::builder().with_step_dt(0.02).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(
            |ui, r: &mut Rig| {
                if r.view.is_none() {
                    r.view = Some(EditorView::open(r.path.clone(), ui.ctx(), None).expect("open"));
                }
                r.view.as_mut().unwrap().show(ui);
            },
            Rig { path, view: None },
        );
        h.run_steps(5);
        h
    }

    fn view<'a>(h: &'a mut Harness<'static, Rig>) -> &'a mut EditorView {
        h.state_mut().view.as_mut().unwrap()
    }

    fn ranges(h: &mut Harness<'static, Rig>) -> Vec<(i64, i64)> {
        view(h).edit.clips.iter().map(|c| (c.start.round() as i64, c.end.round() as i64)).collect()
    }

    #[test]
    fn keyboard_editing_flow() {
        need_ffmpeg!();
        let d = temp_dir("ed-keys");
        let f = d.join("v.mp4");
        synth(&f, 20);
        let mut h = rig(f);
        assert_eq!(ranges(&mut h), [(0, 20)]);

        view(&mut h).seek(10.0);
        h.run_steps(3);
        h.key_press(Key::S);
        h.run_steps(3);
        assert_eq!(ranges(&mut h), [(0, 10), (10, 20)], "S splits at the playhead");
        assert_eq!(view(&mut h).tl.selected, 1);

        h.key_press(Key::Delete);
        h.run_steps(3);
        assert_eq!(ranges(&mut h), [(0, 10)], "Delete removes the selected clip");

        h.key_press_modifiers(Modifiers::CTRL, Key::Z);
        h.run_steps(3);
        assert_eq!(ranges(&mut h), [(0, 10), (10, 20)], "Ctrl+Z brings it back");
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::Z);
        h.run_steps(3);
        assert_eq!(ranges(&mut h), [(0, 10)], "Ctrl+Shift+Z deletes it again");

        h.key_press(Key::Home);
        h.run_steps(3);
        assert_eq!(view(&mut h).pos(), 0.0);
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
        h.run_steps(3);
        assert_eq!(view(&mut h).pos(), 5.0, "Shift+Right jumps 5 s");
        h.key_press(Key::ArrowRight);
        h.run_steps(3);
        assert!((view(&mut h).pos() - 5.04).abs() < 1e-9, "Right steps one frame");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn exports_one_file_per_named_clip_through_the_dialog() {
        need_ffmpeg!();
        let d = temp_dir("ed-export");
        let f = d.join("tape.mp4");
        synth(&f, 20);
        let mut h = rig(f);
        {
            let v = view(&mut h);
            v.edit.split(6.0);
            v.edit.split(13.0);
            v.edit.rename(0, "Wedding");
            v.edit.rename(2, "Beach");
        }
        view(&mut h).open_export();
        h.run_steps(5);

        // set up the dialog: one file per clip, into its own folder, skipping the middle clip
        let out_dir = d.join("out");
        if let Export::Dialog(dlg) = &mut view(&mut h).export {
            dlg.separate = true;
            dlg.dir = out_dir.display().to_string();
            dlg.rows[1].checked = false;
        } else {
            panic!("the export dialog should be open");
        }
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Export").click();
        h.run_steps(5);

        // wait for the export to finish
        let end = Instant::now() + Duration::from_secs(300);
        while Instant::now() < end && !matches!(view(&mut h).export, Export::None) {
            h.run_steps(2);
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(matches!(view(&mut h).export, Export::None), "export did not finish: {}", view(&mut h).status);

        let mut names: Vec<String> =
            std::fs::read_dir(&out_dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        names.sort();
        assert_eq!(names, ["Beach.mp4", "Wedding.mp4"], "the unchecked clip must not be exported");
        assert!((stream_duration(&out_dir.join("Wedding.mp4"), "v") - 6.0).abs() < 0.2);
        assert!((stream_duration(&out_dir.join("Beach.mp4"), "v") - 7.0).abs() < 0.2);
        // the names typed in the dialog stay on the clips
        assert_eq!(view(&mut h).edit.clips[0].name, "Wedding");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn joined_export_asks_before_overwriting() {
        need_ffmpeg!();
        let d = temp_dir("ed-overwrite");
        let f = d.join("tape.mp4");
        synth(&f, 10);
        let target = d.join("tape-edited.mp4");
        std::fs::write(&target, b"already here").unwrap();
        let mut h = rig(f);
        view(&mut h).edit.split(5.0);
        view(&mut h).open_export();
        h.run_steps(5);
        if let Export::Dialog(dlg) = &mut view(&mut h).export {
            dlg.file = target.display().to_string();
        }
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Export").click();
        h.run_steps(5);
        assert!(matches!(view(&mut h).export, Export::Confirm { .. }), "it should ask first");
        assert_eq!(std::fs::read(&target).unwrap(), b"already here", "nothing is overwritten before the answer");
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
        h.run_steps(5);
        assert!(matches!(view(&mut h).export, Export::None));
        assert_eq!(std::fs::read(&target).unwrap(), b"already here");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn export_offers_custom_only_when_the_settings_hold_usable_options() {
        let edit = EditList::new(10.0);
        let names = |d: &ExportDialog| d.qualities().iter().map(|q| q.key()).collect::<Vec<_>>();
        let d = ExportDialog::new(Path::new("/x/a.mp4"), &edit, Quality::Medium, "");
        assert_eq!(names(&d), ["high", "medium", "low"]);
        assert_eq!(d.quality, Quality::Medium, "it starts with the quality chosen in the settings");
        let d = ExportDialog::new(Path::new("/x/a.mp4"), &edit, Quality::Custom, "-c:v libx264 -crf 30");
        assert_eq!(names(&d), ["high", "medium", "low", "custom"]);
        assert_eq!(d.quality, Quality::Custom);
        assert_eq!(d.encoding().args, ["-c:v", "libx264", "-crf", "30"]);
        // Custom chosen in the settings but with nothing usable: do not export with a broken profile
        let d = ExportDialog::new(Path::new("/x/a.mp4"), &edit, Quality::Custom, "-c:v \"oops");
        assert_eq!(d.quality, Quality::High);
        assert_eq!(d.encoding(), Encoding::default());
    }

    #[test]
    fn export_dialog_ok_is_disabled_with_nothing_checked() {
        let mut edit = EditList::new(10.0);
        edit.split(5.0);
        let mut d = ExportDialog::new(Path::new("/x/a.mp4"), &edit, Quality::High, "");
        assert_eq!(d.selected().len(), 2);
        for r in d.rows.iter_mut() {
            r.checked = false;
        }
        assert!(d.selected().is_empty());
    }

    #[test]
    fn the_progress_bar_glides_and_reaches_full_before_the_dialog_closes() {
        need_ffmpeg!();
        let d = temp_dir("ed-progress");
        let f = d.join("tape.mp4");
        synth(&f, 20);
        let mut h = rig(f);
        view(&mut h).edit.split(10.0);
        view(&mut h).open_export();
        h.run_steps(5);
        if let Export::Dialog(dlg) = &mut view(&mut h).export {
            dlg.file = d.join("out.mp4").display().to_string();
        }
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Export").click();

        // one frame every 20 ms: record what the bar shows while the progress dialog is up
        let mut shown: Vec<f32> = vec![];
        let end = Instant::now() + Duration::from_secs(300);
        while Instant::now() < end {
            h.step();
            match &view(&mut h).export {
                Export::Running(_) => shown.push(view(&mut h).export_bar.value()),
                Export::None => break,
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(view(&mut h).export, Export::None), "the export did not finish");
        let distinct = {
            let mut v = shown.clone();
            v.dedup();
            v.len()
        };
        let biggest = shown.windows(2).map(|w| w[1] - w[0]).fold(0.0f32, f32::max);
        println!("{} frames, {distinct} distinct values, biggest step {biggest:.3}, last {:?}", shown.len(), shown.last());
        assert!(distinct >= 15, "the bar only showed {distinct} different values");
        assert!(biggest < 0.1, "the bar jumped {biggest} in one frame");
        assert!(shown.windows(2).all(|w| w[1] >= w[0]), "the bar went backwards");
        // the full bar stays on screen for a moment before the dialog closes, so it is seen at 100%
        assert_eq!(shown.last().copied(), Some(1.0), "the dialog closed before the bar was full");
        assert!(shown.iter().filter(|v| **v == 1.0).count() >= 5, "the full bar should stay up for a few frames");
        assert!(d.join("out.mp4").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_chosen_quality_changes_the_size_of_the_export() {
        need_ffmpeg!();
        let d = temp_dir("ed-quality");
        let f = d.join("tape.mp4");
        synth(&f, 12);
        let mut sizes = vec![];
        for (q, name) in [(Quality::High, "high"), (Quality::Low, "low")] {
            let mut h = rig(f.clone());
            view(&mut h).quality = q;
            view(&mut h).open_export();
            h.run_steps(5);
            let out = d.join(format!("{name}.mp4"));
            if let Export::Dialog(dlg) = &mut view(&mut h).export {
                assert_eq!(dlg.quality, q);
                dlg.file = out.display().to_string();
            }
            h.run_steps(3);
            h.get_by_role_and_label(egui::accesskit::Role::Button, "Export").click();
            let end = Instant::now() + Duration::from_secs(300);
            while Instant::now() < end && !matches!(view(&mut h).export, Export::None) {
                h.run_steps(2);
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(out.exists(), "{name} was not exported");
            sizes.push(std::fs::metadata(&out).unwrap().len());
        }
        println!("exported sizes: high {} B, low {} B", sizes[0], sizes[1]);
        assert!(sizes[1] < sizes[0] * 8 / 10, "Low ({}) should be clearly smaller than High ({})", sizes[1], sizes[0]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_single_named_clip_names_the_file() {
        let mut edit = EditList::new(10.0);
        let file = |edit: &EditList| {
            let d = ExportDialog::new(Path::new("/x/tape.mp4"), edit, Quality::High, "");
            Path::new(&d.file).file_name().unwrap().to_string_lossy().to_string()
        };
        assert_eq!(file(&edit), "tape-edited.mp4", "a single clip without a name keeps the default");
        edit.rename(0, "Wedding / day 1");
        assert_eq!(file(&edit), "Wedding _ day 1.mp4", "the clip's name, made safe for a file name");
        edit.split(5.0);
        assert_eq!(file(&edit), "tape-edited.mp4", "with several clips the file is not named after one of them");
    }

    #[test]
    fn the_file_follows_the_name_of_a_single_clip_until_it_is_edited() {
        need_ffmpeg!();
        let d = temp_dir("ed-follow");
        let f = d.join("tape.mp4");
        synth(&f, 6);
        let mut h = rig(f);
        view(&mut h).open_export();
        h.run_steps(5);
        let file = |h: &mut Harness<'static, Rig>| match &view(h).export {
            Export::Dialog(dlg) => Path::new(&dlg.file).file_name().unwrap().to_string_lossy().to_string(),
            _ => panic!("the dialog should be open"),
        };
        assert_eq!(file(&mut h), "tape-edited.mp4");
        if let Export::Dialog(dlg) = &mut view(&mut h).export {
            dlg.rows[0].name = "Holidays".into(); // typed in the clip's name box
        }
        h.run_steps(3);
        assert_eq!(file(&mut h), "Holidays.mp4", "the file follows what is typed");
        // once the user sets the file themselves, it is theirs
        if let Export::Dialog(dlg) = &mut view(&mut h).export {
            dlg.file = d.join("mine.mp4").display().to_string();
            dlg.rows[0].name = "Other".into();
        }
        h.run_steps(3);
        assert_eq!(file(&mut h), "mine.mp4");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn exporting_a_single_named_clip_tags_it_with_its_name() {
        need_ffmpeg!();
        let d = temp_dir("ed-title");
        let f = d.join("tape.mp4");
        synth(&f, 8);
        let mut h = rig(f);
        view(&mut h).edit.rename(0, "Wedding");
        view(&mut h).open_export();
        h.run_steps(5);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Export").click();
        h.run_steps(5);
        let end = Instant::now() + Duration::from_secs(300);
        while Instant::now() < end && !matches!(view(&mut h).export, Export::None) {
            h.run_steps(2);
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(matches!(view(&mut h).export, Export::None), "export did not finish: {}", view(&mut h).status);
        let out = d.join("Wedding.mp4");
        assert!(out.exists(), "the file takes the clip's name");
        assert_eq!(crate::ffmpeg::read_tag(&out, "title").as_deref(), Some("Wedding"));
        assert!(crate::ffmpeg::read_tag(&out, "date").is_some(), "the date comes from the original");
        let _ = std::fs::remove_dir_all(d);
    }
}
