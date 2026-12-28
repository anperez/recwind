//! The editor screen: playback, timeline, cutting and exporting.

use crate::app::{on_answer, on_click, App, Cx, FieldId};
use crate::audio::AudioOut;
use crate::capture_view::{temp_dir, Repaint};
use crate::editlist::EditList;
use crate::export::{self, ExportHandle, Job};
use crate::ffmpeg::{probe, MediaInfo};
use crate::i18n::{tr, trf};
use crate::meta::{self, Tags};
use crate::player::{Player, Thumbs};
use crate::quality::{Encoding, Quality};
use crate::settings::Settings;
use crate::timeline::{self, clip_label, fmt_time, TimelineState, N_THUMBS};
use crate::ui::{self, Picture, Theme};
use gpui::{div, prelude::*, px, AnyElement, FontWeight, Keystroke, SharedString, Window};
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
    /// The folder proposed for one file per clip. Like `auto_file`: while `dir` still equals it, it follows
    /// the folder of `file`.
    auto_dir: String,
    stem: String,
}

impl ExportDialog {
    fn new(src: &Path, edit: &EditList, quality: Quality, custom: &str) -> Self {
        let dir = src.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(temp_dir);
        let dir = dir.display().to_string();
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
            auto_dir: dir.clone(),
            dir,
            stem,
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

    /// Choose between one video and one file per clip. The destination changes from a file to its folder.
    fn set_separate(&mut self, separate: bool) {
        self.separate = separate;
        let folder = Path::new(self.file.trim()).parent().filter(|p| !p.as_os_str().is_empty());
        if let (true, true, Some(folder)) = (separate, self.dir == self.auto_dir, folder) {
            self.auto_dir = folder.display().to_string();
            self.dir = self.auto_dir.clone();
        }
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

    /// With a single clip, the file follows the clip's name until the user chooses a file themselves.
    fn follow_name(&mut self) {
        if self.rows.len() == 1 && self.file == self.auto_file {
            self.auto_file = Self::default_file(&self.dir, &self.stem, &self.rows);
            self.file = self.auto_file.clone();
        }
    }

    /// The result of the browse button.
    fn picked(&mut self, mut path: PathBuf) {
        if self.is_separate() {
            self.dir = path.display().to_string();
        } else {
            if path.extension().map(|e| !e.eq_ignore_ascii_case("mp4")).unwrap_or(true) {
                path.set_extension("mp4");
            }
            self.file = path.display().to_string();
        }
    }
}

enum Export {
    None,
    Dialog(ExportDialog),
    Confirm { jobs: Vec<Job>, existing: Vec<PathBuf> },
    Running(ExportHandle),
    Failed(String),
}

/// The dialogs of the editor that wait for an answer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Question {
    Export,
    Overwrite,
    Failed,
}

// ------------------------------------------------------------------------------------------ editor

pub struct EditorView {
    pub path: PathBuf,
    pub edit: EditList,
    player: Player,
    pub tl: TimelineState,
    thumbs: Thumbs,
    picture: Picture,
    pub status: String,
    export: Export,
    /// the quality profile chosen in the settings, offered by default when exporting
    quality: Quality,
    custom_args: String,
    export_bar: ui::SmoothBar,
    /// how long the bar has been full, so it can stay on screen for a moment before the dialog closes
    export_full_for: f32,
    repaint: Repaint,
}

impl EditorView {
    pub fn open(path: PathBuf, repaint: Repaint, audio: Option<&AudioOut>) -> Result<Self, String> {
        let info: MediaInfo = probe(&path)?;
        let player = Player::new(path.clone(), info.clone(), audio.map(|a| (a.shared.clone(), a.rate)), repaint.clone())
            .map_err(|e| e.to_string())?;
        let thumbs = Thumbs::start(path.clone(), &info, N_THUMBS, repaint.clone());
        let mut v = EditorView {
            edit: EditList::new(info.duration),
            tl: TimelineState::new(info.duration),
            picture: Picture::default(),
            status: tr("Click the timeline to move · drag the yellow edges to trim · double-click a clip to rename it · mouse wheel to zoom").to_string(),
            export: Export::None,
            quality: Quality::High,
            custom_args: String::new(),
            export_bar: ui::SmoothBar::default(),
            export_full_for: 0.0,
            path,
            player,
            thumbs,
            repaint,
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

    pub fn is_playing(&self) -> bool {
        self.player.is_playing()
    }

    /// Stop everything and free the images, before closing the window or opening another video.
    pub fn close(&mut self, cx: &mut gpui::App) {
        self.player.pause();
        self.picture.clear(cx);
        for image in self.tl.thumbs.iter_mut().filter_map(Option::take) {
            cx.drop_image(image, None);
        }
    }

    fn pos(&self) -> f64 {
        self.player.position()
    }

    // ---------------------------------------------------------------- operations
    pub fn seek(&mut self, t: f64) {
        self.player.seek(t.clamp(0.0, self.edit.duration));
    }

    pub fn step(&mut self, dt: f64) {
        self.seek(self.pos() + dt);
    }

    pub fn toggle_play(&mut self) {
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

    pub fn split(&mut self) {
        let t = self.pos();
        if self.edit.split(t) {
            self.tl.selected = self.edit.clip_index_at(t).unwrap_or(0);
        }
    }

    pub fn delete_clip(&mut self) {
        if self.edit.delete(self.tl.selected) {
            self.tl.clamp_selection(&self.edit);
            let t = self.pos();
            if self.edit.clip_index_at(t).is_none() {
                let to = self.edit.next_start_after(t).unwrap_or_else(|| self.edit.clips.last().map(|c| c.end).unwrap_or(0.0));
                self.seek(to);
            }
        }
    }

    pub fn keep_only(&mut self) {
        if self.edit.keep_only(self.tl.selected) {
            self.tl.selected = 0;
            let s = self.edit.clips[0].start;
            self.seek(s);
        }
    }

    pub fn mark_in(&mut self) {
        let t = self.pos();
        self.edit.begin_edit();
        self.edit.set_start(self.tl.selected, t);
        self.edit.end_edit();
    }

    pub fn mark_out(&mut self) {
        let t = self.pos();
        self.edit.begin_edit();
        self.edit.set_end(self.tl.selected, t);
        self.edit.end_edit();
    }

    pub fn undo(&mut self) {
        if self.edit.undo() {
            self.tl.clamp_selection(&self.edit);
        }
    }

    pub fn redo(&mut self) {
        if self.edit.redo() {
            self.tl.clamp_selection(&self.edit);
        }
    }

    pub fn start_rename(&mut self) {
        self.tl.start_rename(self.tl.selected, &self.edit);
    }

    /// Finish renaming a clip on the timeline, keeping the new name or not.
    pub fn end_rename(&mut self, keep: bool) {
        if let (Some(r), true) = (self.tl.renaming.take(), keep) {
            self.edit.rename(r.index, &r.text);
        }
    }

    // ---------------------------------------------------------------- regularly
    /// Everything that is not drawing. `dt` is the time since the last call. Returns true if there is
    /// something new to draw.
    pub fn tick(&mut self, dt: f32, cx: &mut gpui::App) -> bool {
        let mut changed = self.is_playing() || self.is_busy();
        self.player.update();
        if let Some(f) = self.player.take_frame() {
            self.picture.set(&f, cx);
            changed = true;
        }
        while let Ok((i, w, h, rgb)) = self.thumbs.rx.try_recv() {
            if let Some(slot) = self.tl.thumbs.get_mut(i) {
                *slot = ui::image_from_rgb(w, h, &rgb);
                changed = true;
            }
        }
        // playback skips the parts that were deleted
        if self.player.is_playing() {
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
            changed = true;
        }
        self.advance_export(dt);
        changed
    }

    /// Move the progress bar along, and finish when the export has.
    fn advance_export(&mut self, dt: f32) {
        let Export::Running(h) = &self.export else { return };
        match h.result() {
            Some(Err(e)) => {
                self.export_bar = ui::SmoothBar::default();
                self.export_full_for = 0.0;
                self.status = e.clone();
                self.export = Export::Failed(e);
            }
            result => {
                // The work is done when the result is in; the bar then glides to 100% before closing.
                let was_full = self.export_bar.full();
                self.export_bar.step(if result.is_some() { 1.0 } else { h.progress() }, dt);
                if let (Some(Ok(msg)), true) = (result, was_full) {
                    // Leave the full bar on screen for a moment, so you see it reach 100%, then close.
                    self.export_full_for += dt;
                    if self.export_full_for >= 0.25 {
                        self.status = msg;
                        self.export_bar = ui::SmoothBar::default();
                        self.export_full_for = 0.0;
                        self.export = Export::None;
                    }
                }
            }
        }
    }

    /// A key pressed with the editor on screen. Returns true if it did something.
    pub fn key(&mut self, k: &Keystroke) -> bool {
        let (ctrl, shift) = (k.modifiers.control || k.modifiers.platform, k.modifiers.shift);
        if k.modifiers.alt {
            return false;
        }
        match (ctrl, shift, k.key.as_str()) {
            (true, true, "z") | (true, false, "y") => self.redo(),
            (true, false, "z") => self.undo(),
            (true, false, "e") => self.open_export(),
            (false, false, "space") => self.toggle_play(),
            (false, false, "s") => self.split(),
            (false, false, "delete" | "backspace") => self.delete_clip(),
            (false, false, "i") => self.mark_in(),
            (false, false, "o") => self.mark_out(),
            (false, false, "f2") => self.start_rename(),
            (false, true, "left") => self.step(-5.0),
            (false, true, "right") => self.step(5.0),
            (false, false, "left") => self.step(-FRAME),
            (false, false, "right") => self.step(FRAME),
            (false, _, "home") => self.seek(0.0),
            (false, _, "end") => self.seek(self.edit.duration),
            _ => return false,
        }
        true
    }

    // ---------------------------------------------------------------- exporting
    pub fn open_export(&mut self) {
        if matches!(self.export, Export::None) {
            self.player.pause();
            self.export = Export::Dialog(ExportDialog::new(&self.path, &self.edit, self.quality, &self.custom_args));
        }
    }

    /// The question on screen, if there is one.
    pub fn question(&self) -> Option<Question> {
        match &self.export {
            Export::Dialog(_) => Some(Question::Export),
            Export::Confirm { .. } => Some(Question::Overwrite),
            Export::Failed(_) => Some(Question::Failed),
            Export::None | Export::Running(_) => None,
        }
    }

    pub fn answer(&mut self, yes: bool) {
        match std::mem::replace(&mut self.export, Export::None) {
            // nothing to export: the button is off, and Enter does nothing either
            Export::Dialog(d) if yes && d.selected().is_empty() => self.export = Export::Dialog(d),
            Export::Dialog(d) if yes => self.start_export(d),
            Export::Confirm { jobs, .. } if yes => self.export = Export::Running(export::start(jobs, self.repaint.clone())),
            running @ Export::Running(_) => self.export = running,
            _ => {}
        }
    }

    fn dialog(&mut self) -> Option<&mut ExportDialog> {
        match &mut self.export {
            Export::Dialog(d) => Some(d),
            _ => None,
        }
    }

    /// The text of a box of the export dialog changed.
    pub fn field_changed(&mut self, id: FieldId, text: String) {
        if id == FieldId::ClipOnTimeline {
            if let Some(r) = self.tl.renaming.as_mut() {
                r.text = text;
            }
            return;
        }
        let Some(d) = self.dialog() else { return };
        match id {
            FieldId::ExportName(i) => {
                if let Some(row) = d.rows.get_mut(i) {
                    row.name = text;
                }
                d.follow_name();
            }
            FieldId::ExportFile => d.file = text,
            FieldId::ExportFolder => d.dir = text,
            _ => {}
        }
    }

    fn start_export(&mut self, d: ExportDialog) {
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
            Export::Running(export::start(jobs, self.repaint.clone()))
        } else {
            Export::Confirm { jobs, existing }
        };
    }
}

// -------------------------------------------------------------------------------------------- drawing

/// A click handler that does something with the editor.
fn on_editor(cx: &Cx, f: fn(&mut EditorView)) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    on_click(cx, move |app, _| {
        if let Some(e) = app.editor.as_mut() {
            f(e);
        }
    })
}

fn on_dialog(
    cx: &Cx,
    f: impl Fn(&mut ExportDialog) + 'static,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    on_click(cx, move |app, _| {
        if let Some(d) = app.editor.as_mut().and_then(|e| e.dialog()) {
            f(d);
        }
    })
}

pub fn render(app: &mut App, t: &Theme, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let rename = rename_box(app, window, cx);
    let host = cx.entity();
    let Some(e) = app.editor.as_ref() else { return div().into_any_element() };
    if e.is_playing() {
        window.request_animation_frame(); // the playhead moves smoothly
    }
    let pos = e.pos();
    let multi = e.edit.clips.len() > 1;
    let button = |name: &'static str, enabled: bool, tip: String, f: fn(&mut EditorView)| {
        ui::icon_button(name, 22., None, enabled, tip, t, on_editor(cx, f))
    };
    let tools = ui::row()
        .gap(px(6.))
        .child(ui::icon_button(
            if e.is_playing() { "pause" } else { "play" },
            26.,
            None,
            true,
            format!("{} (Space)", tr("Play / pause")),
            t,
            on_editor(cx, EditorView::toggle_play),
        ))
        .child(button("scissors", true, format!("{} (S)", tr("Split the clip at the current position")), EditorView::split))
        .child(button("trash", multi, format!("{} (Delete)", tr("Delete the selected clip")), EditorView::delete_clip))
        .child(button("crop", multi, tr("Keep only the selected clip").into(), EditorView::keep_only))
        .child(button(
            "pencil",
            true,
            format!("{} (F2)", tr("Rename the selected clip (or double-click it)")),
            EditorView::start_rename,
        ))
        .child(button(
            "mark-in",
            true,
            format!("{} (I)", tr("Selected clip starts at the current position")),
            EditorView::mark_in,
        ))
        .child(button(
            "mark-out",
            true,
            format!("{} (O)", tr("Selected clip ends at the current position")),
            EditorView::mark_out,
        ))
        .child(button("undo", e.edit.can_undo(), format!("{} (Ctrl+Z)", tr("Undo")), EditorView::undo))
        .child(button("redo", e.edit.can_redo(), format!("{} (Ctrl+Shift+Z)", tr("Redo")), EditorView::redo))
        .child(div().flex_1())
        .child(div().flex_none().font_family(ui::MONO).text_size(px(14.5)).font_weight(FontWeight::BOLD).child(format!(
            "{} / {}",
            fmt_time(pos, true),
            fmt_time(e.edit.duration, false)
        )));

    let n = e.edit.clips.len();
    let mut summary = if n == 1 { trf("{n} clip", &[("n", n.to_string())]) } else { trf("{n} clips", &[("n", n.to_string())]) };
    summary += " · ";
    summary += &trf("result: {total}", &[("total", fmt_time(e.edit.total(), true))]);
    if e.edit.total() < e.edit.duration - 0.01 {
        summary += &trf(" (of {dur})", &[("dur", fmt_time(e.edit.duration, false))]);
    }
    let export = ui::icon_text_button("export", tr("Export…"), true, t, on_editor(cx, EditorView::open_export));

    // a small scrollbar for the zoomed timeline
    let thumb = e.tl.thumb(e.edit.duration).map(|(left, width)| {
        let (left, width) = (gpui::relative(left), gpui::relative(width));
        div().absolute().top_0().left(left).w(width).min_w(px(24.)).h_full().rounded_full().bg(t.active)
    });
    let scrolls = thumb.is_some();
    let scrollbar = div().relative().w_full().h(px(10.)).rounded_full().bg(t.raised).children(thumb).when(scrolls, |d| {
        d.child(app.drag_area("timeline-scroll", cx, |app, fraction| {
            if let Some(e) = app.editor.as_mut() {
                e.tl.center_on(fraction, e.edit.duration);
            }
        }))
    });

    let controls = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(8.))
        .px(px(10.))
        .py(px(8.))
        .child(tools)
        .child(div().relative().child(timeline::element(host, &e.tl, &e.edit, pos)).children(rename))
        .child(scrollbar)
        .child(ui::row().child(div().flex_1().min_w_0().truncate().child(summary)).child(export.tooltip(ui::tooltip("Ctrl+E"))));
    let picture = div().flex_1().min_h_0().child(ui::picture(e.picture.image()));
    div().flex().flex_col().flex_1().min_h_0().child(picture).child(controls).into_any_element()
}

/// The box to rename a clip, over the clip on the timeline.
fn rename_box(app: &mut App, window: &mut Window, cx: &mut Cx) -> Option<AnyElement> {
    let e = app.editor.as_ref()?;
    let r = e.tl.renaming.as_ref()?;
    let clip = e.edit.clips.get(r.index)?;
    let (width, room) = (190.0, f32::from(e.tl.rect.size.width));
    let x = e.tl.geo().t2x(clip.start) - f32::from(e.tl.rect.left()) + timeline::HANDLE + 4.0;
    let left = x.clamp(2.0, (room - width - 4.0).max(2.0));
    let (text, hint) = (r.text.clone(), clip_label(&e.edit, r.index));
    let field = app.field(FieldId::ClipOnTimeline, &text, "", false, window, cx);
    field.update(cx, |f, _| f.set_placeholder(hint));
    let top = px(timeline::STRIP_TOP + 4.0);
    Some(div().absolute().left(px(left)).top(top).w(px(width)).occlude().child(field).into_any_element())
}

/// The dialog of the export that is on screen, if any.
pub fn render_dialogs(app: &mut App, t: &Theme, window: &mut Window, cx: &mut Cx) -> Option<AnyElement> {
    let e = app.editor.as_ref()?;
    let answer = |yes: bool| on_answer(cx, yes);
    match &e.export {
        Export::None => None,
        Export::Dialog(_) => export_dialog(app, t, window, cx),
        Export::Confirm { existing, .. } => {
            let files = existing.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
            let text = trf("Already exists:\n{files}\nOverwrite?", &[("files", files)]);
            let buttons = [
                ui::secondary_button(tr("Cancel"), t, answer(false)).into_any_element(),
                ui::primary_button(tr("Overwrite"), true, answer(true)).into_any_element(),
            ];
            Some(ui::dialog(tr("Overwrite"), 520., t, [div().child(text).into_any_element(), ui::button_row(buttons)]))
        }
        Export::Running(h) => {
            let shown = e.export_bar.value();
            let bar = div()
                .relative()
                .h(px(28.))
                .rounded(px(6.))
                .overflow_hidden()
                .bg(t.raised)
                .child(div().absolute().top_0().left_0().h_full().w(gpui::relative(shown)).bg(ui::accent()))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if shown > 0.5 { ui::white() } else { t.text })
                        .child(format!("{}%", (shown * 100.0).round() as u32)),
                );
            let cancel = on_editor(cx, |e| {
                if let Export::Running(h) = &e.export {
                    h.cancel();
                }
            });
            let cancel = h.result().is_none().then(|| ui::secondary_button(tr("Cancel"), t, cancel).into_any_element());
            Some(ui::dialog(tr("Exporting…"), 400., t, [bar.into_any_element(), ui::button_row(cancel)]))
        }
        Export::Failed(msg) => {
            let ok = ui::primary_button(tr("OK"), true, answer(true)).into_any_element();
            Some(ui::dialog(tr("Export"), 480., t, [div().child(msg.clone()).into_any_element(), ui::button_row([ok])]))
        }
    }
}

fn export_dialog(app: &mut App, t: &Theme, window: &mut Window, cx: &mut Cx) -> Option<AnyElement> {
    let d = app.editor.as_mut()?.dialog()?;
    d.follow_name();
    let separate = d.is_separate();
    let (selected, total) = (d.selected().len(), d.rows.len());
    let seconds: f64 = d.rows.iter().filter(|r| r.checked).map(|r| r.duration).sum();
    let summary = trf(
        "{n} of {total} selected · {dur}",
        &[("n", selected.to_string()), ("total", total.to_string()), ("dur", fmt_time(seconds, false))],
    );
    let files = if separate {
        let names = d.outputs().iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).collect::<Vec<_>>();
        Some(names.join(", ")).filter(|n| !n.is_empty())
    } else {
        None
    };
    let rows: Vec<(bool, String, f64)> = d.rows.iter().map(|r| (r.checked, r.name.clone(), r.duration)).collect();
    let target = if separate { d.dir.clone() } else { d.file.clone() };
    let (quality, qualities) = (d.quality, d.qualities());

    let mut list = div().flex().flex_col().gap(px(8.));
    for (i, (checked, name, duration)) in rows.into_iter().enumerate() {
        let toggle = on_dialog(cx, move |d| d.rows[i].checked = !d.rows[i].checked);
        list = list.child(
            ui::row()
                .child(ui::checkbox(format!("clip-{}", i + 1), None, checked, t, toggle))
                .child(div().flex_1().min_w_0().child(app.field(FieldId::ExportName(i), &name, "", false, window, cx)))
                .child(
                    div().flex_none().font_family(ui::MONO).text_size(px(13.)).text_color(t.weak).child(fmt_time(duration, true)),
                ),
        );
    }
    // the list sits on a slightly raised surface so the name boxes read as text fields
    let list = div()
        .id("export-clips")
        .flex_none()
        .max_h(px(210.))
        .overflow_y_scroll()
        .rounded(px(8.))
        .bg(t.raised)
        .p(px(12.))
        .child(list);

    let save_as = (total > 1).then(|| {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .child(ui::section(tr("Save as")))
            .child(ui::radio(
                tr("Join the selected clips into one video"),
                !separate,
                t,
                on_dialog(cx, |d| d.set_separate(false)),
            ))
            .child(ui::radio(tr("One file per clip, named after the clip"), separate, t, on_dialog(cx, |d| d.set_separate(true))))
            .children(files.map(|names| ui::note(trf("Files: {names}", &[("names", names)]), t)))
            .into_any_element()
    });

    let options: Vec<SharedString> = qualities.iter().map(|q| ui::quality_label(*q).into()).collect();
    let choose = app.select("export-quality", ui::quality_label(quality).into(), options, t, cx, move |app, i| {
        if let (Some(d), Some(q)) = (app.editor.as_mut().and_then(|e| e.dialog()), qualities.get(i)) {
            d.quality = *q;
        }
    });
    let quality_row =
        ui::row().child(choose.w(px(180.)).flex_none()).child(ui::note(ui::quality_hint(quality), t).flex_1().min_w_0());

    let id = if separate { FieldId::ExportFolder } else { FieldId::ExportFile };
    let target = app.field(id, &target, "", false, window, cx);
    let browse = on_click(cx, move |app, cx| browse(app, separate, cx));
    let target = ui::row().child(div().flex_1().min_w_0().child(target)).child(ui::icon_text_button(
        "folder",
        tr("Browse…"),
        false,
        t,
        browse,
    ));

    let answer = |yes: bool| on_answer(cx, yes);
    let buttons = [
        ui::secondary_button(tr("Cancel"), t, answer(false)).into_any_element(),
        ui::primary_button(tr("Export"), selected > 0, answer(true)).into_any_element(),
    ];
    let heading = ui::row().justify_between().child(ui::section(tr("Clips"))).child(ui::note(summary, t));
    let mut content = vec![
        ui::note(tr("Choose the clips to export. You can rename them here."), t).into_any_element(),
        heading.into_any_element(),
        list.into_any_element(),
    ];
    content.extend(save_as);
    content.extend([
        ui::section(tr("Quality")).into_any_element(),
        quality_row.into_any_element(),
        ui::section(if separate { tr("Folder") } else { tr("File") }).into_any_element(),
        target.into_any_element(),
        ui::note(tr("Cuts are exact: the clips are re-encoded with the quality chosen above."), t).into_any_element(),
        ui::button_row(buttons),
    ]);
    Some(ui::dialog(tr("Export"), 640., t, content))
}

fn browse(app: &mut App, separate: bool, cx: &mut Cx) {
    let Some(d) = app.editor.as_mut().and_then(|e| e.dialog()) else { return };
    let put = |app: &mut App, path: PathBuf, _: &mut Cx| {
        if let Some(d) = app.editor.as_mut().and_then(|e| e.dialog()) {
            d.picked(path);
        }
    };
    if separate {
        app.pick_existing(true, put, cx);
    } else {
        let file = PathBuf::from(&d.file);
        let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        app.pick_new(dir, &name, put, cx);
    }
}

#[cfg(feature = "screenshot")]
impl EditorView {
    /// Dev only: show the progress dialog at 42%.
    pub fn demo_progress(&mut self) {
        self.export = Export::Running(export::ExportHandle::fake(0.42));
    }

    /// Dev only: the export dialog, saving one file per clip.
    pub fn demo_export_clips(&mut self) {
        self.open_export();
        if let Some(d) = self.dialog() {
            d.set_separate(true);
        }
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
    use crate::app::testing::Rig;
    use crate::testutil::{need_ffmpeg, stream_duration, synth, temp_dir}; // hides the one of the captures
    use gpui::TestAppContext;

    /// The application with a synthetic video of `seconds` open in the editor.
    fn rig<'a>(cx: &'a mut TestAppContext, path: &Path, seconds: u32) -> Rig<'a> {
        if !path.exists() {
            synth(path, seconds);
        }
        let mut r = Rig::new(cx);
        r.with(|app, cx| app.open_editor(path.to_path_buf(), cx));
        r
    }

    fn ranges(r: &mut Rig) -> Vec<(i64, i64)> {
        r.editor(|e| e.edit.clips.iter().map(|c| (c.start.round() as i64, c.end.round() as i64)).collect())
    }

    /// Change the export dialog, which has to be open.
    fn dialog<R>(r: &mut Rig, f: impl FnOnce(&mut ExportDialog) -> R) -> R {
        r.editor(|e| f(e.dialog().expect("the export dialog should be open")))
    }

    fn wait_for_export(r: &mut Rig) {
        r.wait("the export", |app| !app.editor.as_ref().unwrap().is_busy());
        let failed = r.editor(|e| e.question());
        assert_eq!(failed, None, "the export did not finish: {}", r.editor(|e| e.status.clone()));
    }

    #[gpui::test]
    fn keyboard_editing_flow(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-keys");
        let mut r = rig(cx, &d.join("v.mp4"), 20);
        assert_eq!(ranges(&mut r), [(0, 20)]);

        r.editor(|e| e.seek(10.0));
        r.keys("s");
        assert_eq!(ranges(&mut r), [(0, 10), (10, 20)], "S splits at the playhead");
        assert_eq!(r.editor(|e| e.tl.selected), 1);
        r.keys("delete");
        assert_eq!(ranges(&mut r), [(0, 10)], "Delete removes the selected clip");
        r.keys("ctrl-z");
        assert_eq!(ranges(&mut r), [(0, 10), (10, 20)], "Ctrl+Z brings it back");
        r.keys("ctrl-shift-z");
        assert_eq!(ranges(&mut r), [(0, 10)], "Ctrl+Shift+Z deletes it again");

        r.keys("home");
        assert_eq!(r.editor(|e| e.pos()), 0.0);
        r.keys("shift-right");
        assert_eq!(r.editor(|e| e.pos()), 5.0, "Shift+Right jumps 5 s");
        r.keys("right");
        assert!((r.editor(|e| e.pos()) - 5.04).abs() < 1e-9, "Right steps one frame");
        let _ = std::fs::remove_dir_all(d);
    }

    #[gpui::test]
    fn the_mouse_works_on_the_timeline_of_the_window(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-mouse");
        let mut r = rig(cx, &d.join("v.mp4"), 20);
        r.editor(|e| e.edit.split(10.0));
        let at = |r: &mut Rig, t: f64| {
            r.editor(|e| gpui::point(px(e.tl.geo().t2x(t)), e.tl.rect.top() + px(timeline::STRIP_TOP + 30.0)))
        };
        let p = at(&mut r, 15.0);
        r.cx.simulate_click(p, Default::default());
        assert_eq!(r.editor(|e| e.tl.selected), 1);
        assert!((r.editor(|e| e.pos()) - 15.0).abs() < 0.05);

        // drag the left edge of the selected clip from 10 to 12
        let (from, to) = (at(&mut r, 10.0), at(&mut r, 12.0));
        let left = gpui::MouseButton::Left;
        r.cx.simulate_mouse_down(from, left, Default::default());
        r.cx.simulate_mouse_move(to, left, Default::default());
        r.cx.simulate_mouse_up(to, left, Default::default());
        assert_eq!(ranges(&mut r), [(0, 10), (12, 20)]);
        r.keys("ctrl-z");
        assert_eq!(ranges(&mut r), [(0, 10), (10, 20)], "one undo step");
        let _ = std::fs::remove_dir_all(d);
    }

    #[gpui::test]
    fn a_clip_is_renamed_on_the_timeline(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-rename");
        let mut r = rig(cx, &d.join("v.mp4"), 6);
        let name = |r: &mut Rig| r.editor(|e| e.edit.clips[0].name.clone());
        r.keys("f2");
        r.cx.simulate_input("Ski s");
        r.keys("enter");
        assert_eq!(name(&mut r), "Ski s");
        assert_eq!(ranges(&mut r), [(0, 6)], "the S that was typed must not split the clip");
        // the old name starts selected, so typing replaces it; Esc leaves it as it was
        r.keys("f2");
        r.cx.simulate_input("Nope");
        r.keys("escape");
        assert_eq!(name(&mut r), "Ski s");
        r.keys("f2");
        r.cx.simulate_input("Beach");
        r.keys("enter");
        assert_eq!(name(&mut r), "Beach");
        // the shortcuts work again
        r.editor(|e| e.seek(3.0));
        r.keys("s");
        assert_eq!(ranges(&mut r).len(), 2);
        // clicking elsewhere confirms
        r.keys("f2");
        r.cx.simulate_input("End");
        let clock = r.editor(|e| e.tl.rect.origin - gpui::point(px(0.), px(200.)));
        r.cx.simulate_click(clock + gpui::point(px(50.), px(0.)), Default::default());
        assert_eq!(r.editor(|e| e.edit.clips[1].name.clone()), "End");
        assert!(r.editor(|e| e.tl.renaming.is_none()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[gpui::test]
    fn exports_one_file_per_named_clip_through_the_dialog(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-export");
        let mut r = rig(cx, &d.join("tape.mp4"), 20);
        r.editor(|e| {
            e.edit.split(6.0);
            e.edit.split(13.0);
            e.edit.rename(0, "Wedding");
            e.edit.rename(2, "Beach");
        });
        r.click("Export…");
        // one file per clip, into its own folder, skipping the middle clip
        let out_dir = d.join("out");
        r.click("One file per clip, named after the clip");
        r.click("clip-2");
        dialog(&mut r, |dlg| dlg.dir = out_dir.display().to_string());
        r.click("Export");
        wait_for_export(&mut r);

        let mut names: Vec<String> =
            std::fs::read_dir(&out_dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        names.sort();
        assert_eq!(names, ["Beach.mp4", "Wedding.mp4"], "the unchecked clip must not be exported");
        assert!((stream_duration(&out_dir.join("Wedding.mp4"), "v") - 6.0).abs() < 0.2);
        assert!((stream_duration(&out_dir.join("Beach.mp4"), "v") - 7.0).abs() < 0.2);
        // the names typed in the dialog stay on the clips
        assert_eq!(r.editor(|e| e.edit.clips[0].name.clone()), "Wedding");
        let _ = std::fs::remove_dir_all(d);
    }

    #[gpui::test]
    fn one_file_per_clip_asks_for_a_folder_instead_of_a_file(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-folder");
        let mut r = rig(cx, &d.join("tape.mp4"), 6);
        r.editor(|e| e.edit.split(3.0));
        r.click("Export…");
        let target = |r: &mut Rig| dialog(r, |d| if d.is_separate() { d.dir.clone() } else { d.file.clone() });
        let (join, separate) = ("Join the selected clips into one video", "One file per clip, named after the clip");
        assert_eq!(target(&mut r), d.join("tape-edited.mp4").display().to_string());
        r.click(separate);
        assert_eq!(target(&mut r), d.display().to_string(), "the folder of the recording");
        // a file chosen somewhere else takes the folder with it
        r.click(join);
        dialog(&mut r, |dlg| dlg.picked("/videos/holidays.mp4".into()));
        r.click(separate);
        assert_eq!(target(&mut r), "/videos");
        // but not once the user has chosen a folder
        dialog(&mut r, |dlg| dlg.picked("/clips".into()));
        r.click(join);
        assert_eq!(target(&mut r), "/videos/holidays.mp4");
        r.click(separate);
        assert_eq!(target(&mut r), "/clips");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_video_with_no_known_folder_is_exported_to_the_temporary_one() {
        let d = ExportDialog::new(Path::new("tape.mp4"), &EditList::new(10.0), Quality::High, "");
        assert_eq!(d.dir, crate::capture_view::temp_dir().display().to_string());
        assert_eq!(Path::new(&d.file).parent(), Some(Path::new(&d.dir)));
    }

    #[gpui::test]
    fn joined_export_asks_before_overwriting(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-overwrite");
        let target = d.join("tape-edited.mp4");
        let mut r = rig(cx, &d.join("tape.mp4"), 10);
        std::fs::write(&target, b"already here").unwrap();
        r.editor(|e| e.edit.split(5.0));
        r.keys("ctrl-e");
        r.click("Export");
        assert_eq!(r.editor(|e| e.question()), Some(Question::Overwrite), "it should ask first");
        assert_eq!(std::fs::read(&target).unwrap(), b"already here", "nothing is overwritten before the answer");
        r.click("Cancel");
        assert_eq!(r.editor(|e| e.question()), None);
        assert_eq!(std::fs::read(&target).unwrap(), b"already here");
        let _ = std::fs::remove_dir_all(d);
    }

    #[gpui::test]
    fn the_progress_bar_glides_and_reaches_full_before_the_dialog_closes(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-progress");
        let mut r = rig(cx, &d.join("tape.mp4"), 20);
        r.editor(|e| e.edit.split(10.0));
        r.keys("ctrl-e");
        r.click("Export");
        assert!(r.shows("dialog:Exporting…"));
        let shown = std::cell::RefCell::new(vec![]);
        r.wait("the export", |app| {
            let e = app.editor.as_ref().unwrap();
            if e.is_busy() {
                shown.borrow_mut().push(e.export_bar.value());
            }
            !e.is_busy()
        });
        let shown = shown.into_inner();
        let biggest = shown.windows(2).map(|w| w[1] - w[0]).fold(0.0f32, f32::max);
        assert!(biggest < 0.35, "the bar jumped {biggest} at once");
        assert!(shown.windows(2).all(|w| w[1] >= w[0]), "the bar went backwards");
        // the full bar stays on screen for a moment before the dialog closes, so it is seen at 100%
        assert_eq!(shown.last().copied(), Some(1.0), "the dialog closed before the bar was full");
        assert!(d.join("tape-edited.mp4").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[gpui::test]
    fn the_chosen_quality_changes_the_size_of_the_export(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-quality");
        let mut r = rig(cx, &d.join("tape.mp4"), 12);
        let mut sizes = vec![];
        for q in ["High", "Low"] {
            r.keys("ctrl-e");
            let out = d.join(format!("{q}.mp4"));
            dialog(&mut r, |dlg| dlg.file = out.display().to_string());
            let list = r.bounds("select:export-quality").unwrap();
            r.cx.simulate_click(list.center(), Default::default());
            r.click(q);
            r.click("Export");
            wait_for_export(&mut r);
            sizes.push(std::fs::metadata(&out).expect("the export").len());
        }
        assert!(sizes[1] < sizes[0] * 8 / 10, "Low ({}) should be clearly smaller than High ({})", sizes[1], sizes[0]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[gpui::test]
    fn the_file_follows_the_name_of_a_single_clip_until_it_is_edited(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-follow");
        let mut r = rig(cx, &d.join("tape.mp4"), 6);
        r.keys("ctrl-e");
        let file = |r: &mut Rig| dialog(r, |dlg| Path::new(&dlg.file).file_name().unwrap().to_string_lossy().to_string());
        assert_eq!(file(&mut r), "tape-edited.mp4");
        r.editor(|e| e.field_changed(FieldId::ExportName(0), "Holidays".into()));
        assert_eq!(file(&mut r), "Holidays.mp4", "the file follows what is typed");
        // once the user sets the file themselves, it is theirs
        r.editor(|e| e.field_changed(FieldId::ExportFile, d.join("mine.mp4").display().to_string()));
        r.editor(|e| e.field_changed(FieldId::ExportName(0), "Other".into()));
        assert_eq!(file(&mut r), "mine.mp4");
        let _ = std::fs::remove_dir_all(d);
    }

    #[gpui::test]
    fn exporting_a_single_named_clip_tags_it_with_its_name(cx: &mut TestAppContext) {
        need_ffmpeg!();
        let d = temp_dir("ed-title");
        let mut r = rig(cx, &d.join("tape.mp4"), 8);
        r.editor(|e| e.edit.rename(0, "Wedding"));
        r.keys("ctrl-e");
        r.keys("enter");
        wait_for_export(&mut r);
        let out = d.join("Wedding.mp4");
        assert!(out.exists(), "the file takes the clip's name");
        assert_eq!(crate::ffmpeg::read_tag(&out, "title").as_deref(), Some("Wedding"));
        assert!(crate::ffmpeg::read_tag(&out, "date").is_some(), "the date comes from the original");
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
}
