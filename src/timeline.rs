//! QuickTime-style timeline: thumbnail strip, clips with trim handles, playhead and zoom.

use crate::editlist::EditList;
use crate::i18n::{tr, trf};
use crate::player::THUMB_H;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
};

pub const N_THUMBS: usize = 32;
const RULER_H: f32 = 22.0;
const STRIP_H: f32 = THUMB_H as f32;
const HANDLE: f32 = 7.0;
const YELLOW: Color32 = Color32::from_rgb(0xf5, 0xc5, 0x18);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Drag {
    Head,
    Start,
    End,
}

pub struct Renaming {
    pub index: usize,
    pub text: String,
    first_frame: bool,
}

pub struct TimelineState {
    pub view_start: f64,
    pub span: f64,
    pub selected: usize,
    drag: Option<Drag>,
    pub thumbs: Vec<Option<TextureHandle>>,
    pub renaming: Option<Renaming>,
}

/// What the user did on the timeline this frame.
#[derive(Debug)]
pub struct Output {
    /// move the playhead / video to this time
    pub seek: Option<f64>,
    /// the clips changed (also while dragging an edge)
    pub edited: bool,
    /// an edge was released (an undo step was recorded)
    pub edit_finished: bool,
    /// a name was confirmed: (clip index, new name)
    pub renamed: Option<(usize, String)>,
    /// where the timeline was drawn (used by the tests to aim the mouse)
    pub rect: Rect,
}

pub fn clip_label(edit: &EditList, i: usize) -> String {
    let c = &edit.clips[i];
    if c.name.is_empty() {
        trf("Clip {n}", &[("n", (i + 1).to_string())])
    } else {
        c.name.clone()
    }
}

/// `HH:MM:SS`, or `HH:MM:SS.cc` with centiseconds.
pub fn fmt_time(t: f64, centis: bool) -> String {
    let t = t.max(0.0);
    let (h, m, s) = ((t / 3600.0) as u32, ((t % 3600.0) / 60.0) as u32, t % 60.0);
    let base = format!("{h:02}:{m:02}:{:02}", s as u32);
    if centis {
        format!("{base}.{:02}", ((s * 100.0) as u32) % 100)
    } else {
        base
    }
}

impl Default for Output {
    fn default() -> Self {
        Output { seek: None, edited: false, edit_finished: false, renamed: None, rect: Rect::NOTHING }
    }
}

impl TimelineState {
    pub fn new(duration: f64) -> Self {
        TimelineState {
            view_start: 0.0,
            span: duration.max(0.001),
            selected: 0,
            drag: None,
            thumbs: (0..N_THUMBS).map(|_| None).collect(),
            renaming: None,
        }
    }

    pub fn select(&mut self, i: usize, edit: &EditList) {
        self.selected = i.min(edit.clips.len().saturating_sub(1));
    }

    pub fn clamp_selection(&mut self, edit: &EditList) {
        self.select(self.selected, edit);
    }

    pub fn start_rename(&mut self, i: usize, edit: &EditList) {
        if i < edit.clips.len() {
            self.selected = i;
            self.renaming = Some(Renaming { index: i, text: edit.clips[i].name.clone(), first_frame: true });
        }
    }

    pub fn set_view(&mut self, start: f64, span: Option<f64>, duration: f64) {
        if let Some(s) = span {
            self.span = s.clamp(2.0_f64.min(duration), duration);
        }
        self.view_start = start.clamp(0.0, (duration - self.span).max(0.0));
    }

    /// Keep the playhead on screen while playing.
    pub fn follow(&mut self, t: f64, duration: f64) {
        if self.drag.is_none() && !(self.view_start <= t && t <= self.view_start + self.span) {
            self.set_view(t - 0.1 * self.span, None, duration);
        }
    }
}

fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

struct Geo {
    rect: Rect,
    view_start: f64,
    span: f64,
}

impl Geo {
    fn t2x(&self, t: f64) -> f32 {
        self.rect.left() + ((t - self.view_start) / self.span) as f32 * self.rect.width()
    }
    fn x2t(&self, x: f32) -> f64 {
        self.view_start + ((x - self.rect.left()) / self.rect.width().max(1.0)) as f64 * self.span
    }
}

/// Draw the timeline and handle the mouse. Returns what happened.
pub fn show(ui: &mut Ui, st: &mut TimelineState, edit: &mut EditList, playhead: f64, label_color: Color32) -> Output {
    let mut out = Output::default();
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, RULER_H + STRIP_H + 10.0), Sense::click_and_drag());
    let duration = edit.duration;
    if st.selected >= edit.clips.len() {
        st.selected = edit.clips.len().saturating_sub(1);
    }
    out.rect = rect;
    let geo = Geo { rect, view_start: st.view_start, span: st.span };
    let strip = Rect::from_min_size(Pos2::new(rect.left(), rect.top() + RULER_H), Vec2::new(rect.width(), STRIP_H));

    // ---------------------------------------------------------------- mouse
    let editing_name = st.renaming.is_some();
    if resp.hovered() && !editing_name {
        // one step per wheel notch (events), not the smoothed delta that spreads over many frames
        let (scroll, shift) = ui.input(|i| {
            let mut d = Vec2::ZERO;
            for e in &i.events {
                if let egui::Event::MouseWheel { delta, .. } = e {
                    d += *delta;
                }
            }
            (d, i.modifiers.shift)
        });
        if scroll.x != 0.0 || (shift && scroll.y != 0.0) {
            let d = if scroll.x != 0.0 { scroll.x } else { scroll.y };
            st.set_view(st.view_start - st.span * 0.1 * d.signum() as f64, None, duration);
        } else if scroll.y != 0.0 {
            let x = ui.input(|i| i.pointer.hover_pos()).map(|p| p.x).unwrap_or(rect.center().x);
            let t0 = geo.x2t(x);
            let span = (st.span * if scroll.y > 0.0 { 0.8 } else { 1.25 }).clamp(2.0_f64.min(duration), duration);
            let frac = ((x - rect.left()) / rect.width().max(1.0)) as f64;
            st.set_view(t0 - frac * span, Some(span), duration);
        }
    }

    let clamp_t = |t: f64| t.clamp(0.0, duration);
    let pointer = ui.input(|i| i.pointer.hover_pos());
    if !editing_name {
        if ui.input(|i| i.pointer.primary_pressed()) && resp.hovered() {
            if let Some(p) = pointer {
                let t = clamp_t(geo.x2t(p.x));
                let in_strip = p.y >= rect.top() + RULER_H;
                let sel = edit.clips.get(st.selected).cloned();
                let near_start = sel.as_ref().map(|c| (p.x - geo.t2x(c.start)).abs() <= HANDLE).unwrap_or(false);
                let near_end = sel.as_ref().map(|c| (p.x - geo.t2x(c.end)).abs() <= HANDLE).unwrap_or(false);
                if in_strip && near_start {
                    st.drag = Some(Drag::Start);
                    edit.begin_edit();
                } else if in_strip && near_end {
                    st.drag = Some(Drag::End);
                    edit.begin_edit();
                } else {
                    if in_strip {
                        if let Some(i) = edit.clip_index_at(t) {
                            st.selected = i;
                        }
                    }
                    st.drag = Some(Drag::Head);
                    out.seek = Some(t);
                }
            }
        }
        if let (Some(drag), Some(p)) = (st.drag, pointer) {
            if ui.input(|i| i.pointer.primary_down()) {
                let t = clamp_t(geo.x2t(p.x));
                match drag {
                    Drag::Head => out.seek = Some(t),
                    Drag::Start => {
                        out.seek = Some(edit.set_start(st.selected, t));
                        out.edited = true;
                    }
                    Drag::End => {
                        out.seek = Some(edit.set_end(st.selected, t));
                        out.edited = true;
                    }
                }
            }
        }
        if ui.input(|i| i.pointer.primary_released()) {
            if matches!(st.drag, Some(Drag::Start | Drag::End)) && edit.end_edit() {
                out.edit_finished = true;
            }
            st.drag = None;
        }
        if resp.double_clicked() {
            if let Some(p) = pointer {
                if p.y >= rect.top() + RULER_H {
                    if let Some(i) = edit.clip_index_at(clamp_t(geo.x2t(p.x))) {
                        st.start_rename(i, edit);
                    }
                }
            }
        }
        // resize cursor near the edges of the selected clip
        if let (Some(p), Some(c)) = (pointer, edit.clips.get(st.selected)) {
            if resp.hovered()
                && p.y >= rect.top() + RULER_H
                && ((p.x - geo.t2x(c.start)).abs() <= HANDLE || (p.x - geo.t2x(c.end)).abs() <= HANDLE)
            {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
        }
    }

    // ---------------------------------------------------------------- painting
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_rgb(0x1b, 0x1b, 0x1b));
    paint_ruler(&painter, &geo);
    painter.rect_filled(strip, 0.0, Color32::from_rgb(0x2a, 0x2a, 0x2a));
    paint_thumbs(&painter, &geo, strip, st, duration);

    // outside the clips: darkened
    let shade = Color32::from_black_alpha(185);
    let mut cursor = 0.0;
    for c in edit.clips.iter().map(Some).chain(std::iter::once(None)) {
        let end = c.map(|c| c.start).unwrap_or(duration);
        if end > cursor {
            let (x0, x1) = (geo.t2x(cursor).max(rect.left()), geo.t2x(end).min(rect.right()));
            if x1 > x0 {
                painter.rect_filled(Rect::from_min_max(Pos2::new(x0, strip.top()), Pos2::new(x1, strip.bottom())), 0.0, shade);
            }
        }
        if let Some(c) = c {
            cursor = c.end;
        }
    }

    // clips
    for (i, c) in edit.clips.iter().enumerate() {
        let r = Rect::from_min_max(Pos2::new(geo.t2x(c.start), strip.top()), Pos2::new(geo.t2x(c.end), strip.bottom()));
        let sel = i == st.selected;
        painter.rect_stroke(
            r.shrink(1.0),
            0.0,
            stroke(if sel { 3.0 } else { 1.5 }, if sel { YELLOW } else { Color32::from_rgb(0x9a, 0x8a, 0x3a) }),
            StrokeKind::Inside,
        );
        paint_label(&painter, &clip_label(edit, i), !c.name.is_empty(), sel, r, rect, label_color);
        if sel {
            for x in [r.left(), r.right() - HANDLE] {
                painter.rect_filled(Rect::from_min_size(Pos2::new(x, strip.top()), Vec2::new(HANDLE, STRIP_H)), 2.0, YELLOW);
            }
            for x in [r.left() + HANDLE / 2.0, r.right() - HANDLE / 2.0] {
                painter.line_segment(
                    [Pos2::new(x, strip.top() + 20.0), Pos2::new(x, strip.bottom() - 20.0)],
                    stroke(1.5, Color32::from_rgb(0x22, 0x22, 0x22)),
                );
            }
        }
    }

    // playhead
    let x = geo.t2x(playhead);
    if x >= rect.left() - 6.0 && x <= rect.right() + 6.0 {
        let red = Color32::from_rgb(0xff, 0x40, 0x40);
        painter.line_segment([Pos2::new(x, rect.top() + RULER_H - 4.0), Pos2::new(x, rect.bottom())], stroke(2.0, red));
        painter.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(x - 6.0, rect.top() + RULER_H - 12.0),
                Pos2::new(x + 6.0, rect.top() + RULER_H - 12.0),
                Pos2::new(x, rect.top() + RULER_H - 2.0),
            ],
            red,
            Stroke::NONE,
        ));
    }

    // ---------------------------------------------------------------- inline rename
    if let Some(r) = st.renaming.as_mut() {
        if r.index >= edit.clips.len() {
            st.renaming = None;
        } else {
            let c = &edit.clips[r.index];
            let left = (geo.t2x(c.start) + HANDLE + 4.0).clamp(rect.left() + 2.0, (rect.right() - 194.0).max(rect.left() + 2.0));
            let pos = Pos2::new(left, strip.top() + 4.0);
            let hint = clip_label(edit, r.index);
            let id = egui::Id::new("clip-rename");
            let mut done: Option<bool> = None; // Some(true) = commit, Some(false) = cancel
            egui::Area::new(id).fixed_pos(pos).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
                let mut te =
                    egui::TextEdit::singleline(&mut r.text).desired_width(190.0).hint_text(hint).id(id.with("edit")).show(ui);
                if r.first_frame {
                    te.response.request_focus();
                    let len = r.text.chars().count();
                    te.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(len),
                    )));
                    te.state.store(ui.ctx(), te.response.id);
                    r.first_frame = false;
                } else if ui.input(|i| i.key_pressed(Key::Escape)) {
                    done = Some(false);
                } else if te.response.lost_focus() {
                    done = Some(true); // Enter or clicking elsewhere confirm
                }
            });
            if let Some(commit) = done {
                if commit {
                    out.renamed = Some((r.index, r.text.clone()));
                }
                st.renaming = None;
            }
        }
    }

    out
}

fn paint_ruler(p: &egui::Painter, g: &Geo) {
    let steps = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0];
    let want = g.span / (g.rect.width() as f64 / 90.0).max(1.0);
    let step = steps.iter().copied().find(|s| *s >= want).unwrap_or(7200.0);
    let mut t = (g.view_start / step).floor() * step;
    while t <= g.view_start + g.span {
        let x = g.t2x(t);
        p.line_segment(
            [Pos2::new(x, g.rect.top() + RULER_H - 6.0), Pos2::new(x, g.rect.top() + RULER_H - 1.0)],
            stroke(1.0, Color32::from_gray(170)),
        );
        p.text(
            Pos2::new(x + 3.0, g.rect.top() + 2.0),
            Align2::LEFT_TOP,
            fmt_time(t, false),
            FontId::proportional(10.0),
            Color32::from_gray(170),
        );
        t += step;
    }
}

fn paint_thumbs(p: &egui::Painter, g: &Geo, strip: Rect, st: &TimelineState, duration: f64) {
    let slot = duration / N_THUMBS as f64;
    for (i, tex) in st.thumbs.iter().enumerate() {
        let Some(tex) = tex else { continue };
        let (x0, x1) = (g.t2x(i as f64 * slot), g.t2x((i + 1) as f64 * slot));
        if x1 < strip.left() || x0 > strip.right() {
            continue;
        }
        let w = x1 - x0;
        // centered crop if the slot is narrower than the image, to avoid distortion
        let ratio = tex.size()[0] as f32 / tex.size()[1] as f32;
        let visible = if w < strip.height() * ratio { w / (strip.height() * ratio) } else { 1.0 };
        let u0 = (1.0 - visible) / 2.0;
        let uv = Rect::from_min_max(Pos2::new(u0, 0.0), Pos2::new(u0 + visible, 1.0));
        let dest = Rect::from_min_max(Pos2::new(x0, strip.top()), Pos2::new(x1, strip.bottom())).intersect(p.clip_rect());
        // only the visible part of a partly hidden thumbnail
        if dest.width() > 0.0 {
            let full = Rect::from_min_max(Pos2::new(x0, strip.top()), Pos2::new(x1, strip.bottom()));
            let (fu0, fu1) = (
                uv.left() + (dest.left() - full.left()) / full.width() * uv.width(),
                uv.left() + (dest.right() - full.left()) / full.width() * uv.width(),
            );
            p.image(tex.id(), dest, Rect::from_min_max(Pos2::new(fu0, 0.0), Pos2::new(fu1, 1.0)), Color32::WHITE);
        }
    }
}

fn paint_label(p: &egui::Painter, text: &str, named: bool, selected: bool, clip: Rect, bounds: Rect, _color: Color32) {
    let (left, right) = (clip.left().max(bounds.left()), clip.right().min(bounds.right()));
    let room = right - left - 2.0 * (HANDLE + 4.0);
    if room < 36.0 {
        return;
    }
    let font = FontId::proportional(12.5);
    let color = if named || selected { Color32::WHITE } else { Color32::from_gray(0xcf) };
    // elide to the available width
    let mut shown = text.to_string();
    let measure = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), color).size().x;
    while shown.chars().count() > 1 && measure(&shown) > room - 12.0 {
        shown.pop();
        shown = shown.trim_end().to_string();
        if !shown.ends_with('…') {
            shown.push('…');
        }
        if shown.chars().count() <= 2 {
            break;
        }
        shown.pop();
    }
    let galley = p.layout_no_wrap(shown, font, color);
    let box_rect = Rect::from_min_size(Pos2::new(left + HANDLE + 4.0, clip.top() + 6.0), galley.size() + Vec2::new(12.0, 4.0));
    p.rect_filled(box_rect, 4.0, Color32::from_black_alpha(170));
    p.galley(box_rect.min + Vec2::new(6.0, 2.0), galley, color);
}

/// A small horizontal scrollbar for the zoomed timeline. Returns the new view start if dragged.
pub fn scrollbar(ui: &mut Ui, st: &TimelineState, duration: f64) -> Option<f64> {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 10.0), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    if st.span >= duration - 0.01 {
        return None;
    }
    let frac = (st.span / duration) as f32;
    let thumb_w = (rect.width() * frac).max(24.0);
    let travel = rect.width() - thumb_w;
    let pos = (st.view_start / (duration - st.span)) as f32 * travel;
    let thumb = Rect::from_min_size(Pos2::new(rect.left() + pos, rect.top()), Vec2::new(thumb_w, rect.height()));
    painter.rect_filled(thumb, 4.0, ui.visuals().widgets.inactive.bg_fill.gamma_multiply(2.0));
    if (resp.dragged() || resp.clicked()) && travel > 0.0 {
        if let Some(p) = resp.interact_pointer_pos() {
            let f = ((p.x - rect.left() - thumb_w / 2.0) / travel).clamp(0.0, 1.0) as f64;
            return Some(f * (duration - st.span));
        }
    }
    None
}

#[allow(dead_code)]
fn unused(_: &str) -> &'static str {
    tr("Clip")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_times() {
        assert_eq!(fmt_time(0.0, false), "00:00:00");
        assert_eq!(fmt_time(3725.5, false), "01:02:05");
        assert_eq!(fmt_time(25.0, true), "00:00:25.00");
        assert_eq!(fmt_time(1.239, true), "00:00:01.23");
    }

    #[test]
    fn zoom_and_pan_stay_inside_the_video() {
        let mut st = TimelineState::new(100.0);
        st.set_view(-5.0, Some(20.0), 100.0);
        assert_eq!((st.view_start, st.span), (0.0, 20.0));
        st.set_view(500.0, None, 100.0);
        assert_eq!(st.view_start, 80.0);
        st.set_view(0.0, Some(0.1), 100.0);
        assert_eq!(st.span, 2.0); // never closer than 2 s
        st.set_view(0.0, Some(1e9), 100.0);
        assert_eq!(st.span, 100.0);
    }

    #[test]
    fn follow_scrolls_only_when_the_playhead_leaves() {
        let mut st = TimelineState::new(100.0);
        st.set_view(0.0, Some(20.0), 100.0);
        st.follow(10.0, 100.0);
        assert_eq!(st.view_start, 0.0);
        st.follow(50.0, 100.0);
        assert!(st.view_start > 40.0 && st.view_start <= 50.0);
    }

    // ---- interaction tests: the real widget, driven with synthetic mouse and keyboard events

    use egui_kittest::Harness;

    struct Rig {
        st: TimelineState,
        edit: EditList,
        playhead: f64,
        last: Output,
        seeks: Vec<f64>,
        renamed: Vec<(usize, String)>,
        finished: usize,
    }

    fn rig(duration: f64, split_at: &[f64]) -> Harness<'static, Rig> {
        let mut edit = EditList::new(duration);
        for t in split_at {
            edit.split(*t);
        }
        let r = Rig {
            st: TimelineState::new(duration),
            edit,
            playhead: 0.0,
            last: Output::default(),
            seeks: vec![],
            renamed: vec![],
            finished: 0,
        };
        // a short time step: egui only sees two clicks as a double click if they are < 0.3 s apart
        let mut h = Harness::builder().with_step_dt(0.02).build_ui_state(
            |ui, r: &mut Rig| {
                let out = show(ui, &mut r.st, &mut r.edit, r.playhead, Color32::WHITE);
                if let Some(t) = out.seek {
                    r.seeks.push(t);
                    r.playhead = t;
                }
                if let Some(n) = out.renamed.clone() {
                    r.renamed.push(n);
                }
                if out.edit_finished {
                    r.finished += 1;
                }
                r.last = out;
            },
            r,
        );
        h.set_size(Vec2::new(1000.0, 200.0));
        h.run();
        h
    }

    /// Screen position of time `t` (seconds), in the middle of the strip.
    fn at(h: &Harness<'static, Rig>, t: f64) -> Pos2 {
        let r = &h.state().last.rect;
        let s = &h.state().st;
        Pos2::new(r.left() + ((t - s.view_start) / s.span) as f32 * r.width(), r.top() + RULER_H + STRIP_H / 2.0)
    }

    fn press(h: &Harness<'static, Rig>, p: Pos2) {
        h.event(egui::Event::PointerMoved(p));
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        });
    }

    fn release(h: &Harness<'static, Rig>, p: Pos2) {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        });
    }

    use eframe::egui::Modifiers;

    #[test]
    fn clicking_a_clip_selects_it_and_moves_the_playhead() {
        let mut h = rig(100.0, &[30.0, 60.0]);
        let p = at(&h, 45.0);
        press(&h, p);
        h.run();
        release(&h, p);
        h.run();
        assert_eq!(h.state().st.selected, 1);
        let t = *h.state().seeks.last().expect("a seek was requested");
        assert!((t - 45.0).abs() < 0.6, "seek went to {t}");
    }

    #[test]
    fn dragging_the_edge_of_the_selected_clip_trims_it_and_records_one_undo_step() {
        let mut h = rig(100.0, &[30.0, 60.0]);
        h.state_mut().st.selected = 2; // the last clip, 60..100
        h.run();
        let start = at(&h, 60.0);
        press(&h, start);
        h.run();
        let target = at(&h, 75.0);
        h.event(egui::Event::PointerMoved(Pos2::new((start.x + target.x) / 2.0, start.y)));
        h.run();
        h.event(egui::Event::PointerMoved(target));
        h.run();
        release(&h, target);
        h.run();
        let c = &h.state().edit.clips[2];
        assert!((c.start - 75.0).abs() < 0.6, "the clip now starts at {}", c.start);
        assert_eq!(c.end, 100.0);
        assert_eq!(h.state().edit.clips[1].end, 60.0, "the neighbour must not move");
        assert_eq!(h.state().finished, 1, "exactly one undo step");
        assert!(h.state_mut().edit.undo());
        assert_eq!(h.state().edit.clips[2].start, 60.0);
    }

    #[test]
    fn double_click_renames_a_clip_inline() {
        let mut h = rig(100.0, &[50.0]);
        let p = at(&h, 75.0);
        for _ in 0..2 {
            press(&h, p);
            h.step();
            release(&h, p);
            h.step();
        }
        h.run();
        assert!(h.state().st.renaming.is_some(), "the inline editor should be open");
        h.event(egui::Event::Text("Beach".into()));
        h.run();
        h.key_press(Key::Enter);
        h.run();
        assert!(h.state().st.renaming.is_none());
        assert_eq!(h.state().renamed, [(1, "Beach".to_string())]);
    }

    #[test]
    fn escape_cancels_a_rename() {
        let mut h = rig(100.0, &[50.0]);
        h.state_mut().st.start_rename(0, &EditList::new(100.0));
        h.run();
        h.event(egui::Event::Text("Nope".into()));
        h.run();
        h.key_press(Key::Escape);
        h.run();
        assert!(h.state().st.renaming.is_none());
        assert!(h.state().renamed.is_empty());
    }

    #[test]
    fn the_wheel_zooms_around_the_pointer() {
        let mut h = rig(100.0, &[]);
        let p = at(&h, 50.0);
        h.event(egui::Event::PointerMoved(p));
        h.run();
        let before = h.state().st.span;
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(30); // egui animates the scroll, so it keeps asking for repaints
        let st = &h.state().st;
        assert!(st.span < before, "zoomed in: {} -> {}", before, st.span);
        // the time under the pointer stays (roughly) where it was
        assert!(st.view_start < 50.0 && st.view_start + st.span > 50.0);
    }
}
