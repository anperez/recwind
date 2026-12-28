//! QuickTime-style timeline: thumbnail strip, clips with trim handles, playhead and zoom.
//!
//! `TimelineState` holds what the mouse does, without any drawing, and `Drawing` paints it.

use crate::editlist::EditList;
use crate::i18n::trf;
use crate::player::THUMB_H;
use crate::ui::{clipped, shade};
use gpui::{
    canvas, fill, point, prelude::*, px, quad, rgb, size, App, BorderStyle, Bounds, CursorStyle, DispatchPhase, Entity, Hitbox,
    HitboxBehavior, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, RenderImage,
    ScrollDelta, ScrollEvent, ShapedLine, SharedString, TextAlign, TextRun, Window,
};
use std::sync::Arc;

pub const N_THUMBS: usize = 32;
const RULER_H: f32 = 22.0;
const STRIP_H: f32 = THUMB_H as f32;
pub const HEIGHT: f32 = RULER_H + STRIP_H + 10.0;
/// Where the strip starts, from the top of the timeline.
pub const STRIP_TOP: f32 = RULER_H;
pub const HANDLE: f32 = 7.0;
/// Points of trackpad scrolling that count as one notch of a mouse wheel.
const NOTCH: f32 = 40.0;

fn yellow() -> Hsla {
    rgb(0xf5c518).into()
}

fn gray(v: u8) -> Hsla {
    gpui::opaque_grey(v as f32 / 255.0, 1.0)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Drag {
    Head,
    Start,
    End,
}

pub struct Renaming {
    pub index: usize,
    pub text: String,
}

/// Which part of the video is on screen, and where: converts between seconds and window coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Geo {
    pub rect: Bounds<Pixels>,
    view_start: f64,
    span: f64,
}

impl Geo {
    pub fn t2x(&self, t: f64) -> f32 {
        f32::from(self.rect.left()) + ((t - self.view_start) / self.span) as f32 * self.width()
    }

    fn x2t(&self, x: f32) -> f64 {
        self.view_start + ((x - f32::from(self.rect.left())) / self.width().max(1.0)) as f64 * self.span
    }

    fn width(&self) -> f32 {
        self.rect.size.width.into()
    }

    fn strip(&self) -> Bounds<Pixels> {
        Bounds::new(point(self.rect.left(), self.rect.top() + px(RULER_H)), size(self.rect.size.width, px(STRIP_H)))
    }

    /// A box in the strip, from `x0` to `x1`.
    fn in_strip(&self, x0: f32, x1: f32) -> Bounds<Pixels> {
        let s = self.strip();
        Bounds::from_corners(point(px(x0), s.top()), point(px(x1.max(x0)), s.bottom()))
    }
}

pub struct TimelineState {
    pub view_start: f64,
    pub span: f64,
    pub selected: usize,
    drag: Option<Drag>,
    pub thumbs: Vec<Option<Arc<RenderImage>>>,
    pub renaming: Option<Renaming>,
    /// where it was last drawn
    pub rect: Bounds<Pixels>,
    /// trackpad scrolling that does not add up to a notch yet
    scrolled: f32,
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

impl TimelineState {
    pub fn new(duration: f64) -> Self {
        TimelineState {
            view_start: 0.0,
            span: duration.max(0.001),
            selected: 0,
            drag: None,
            thumbs: (0..N_THUMBS).map(|_| None).collect(),
            renaming: None,
            rect: Bounds::default(),
            scrolled: 0.0,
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
            self.renaming = Some(Renaming { index: i, text: edit.clips[i].name.clone() });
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

    pub fn geo(&self) -> Geo {
        Geo { rect: self.rect, view_start: self.view_start, span: self.span }
    }

    // ---------------------------------------------------------------- mouse
    /// The edge of the selected clip under `p`, if any.
    fn edge_at(&self, p: Point<Pixels>, edit: &EditList) -> Option<Drag> {
        let g = self.geo();
        if p.y < g.strip().top() {
            return None;
        }
        let c = edit.clips.get(self.selected)?;
        let near = |t: f64| (f32::from(p.x) - g.t2x(t)).abs() <= HANDLE;
        if near(c.start) {
            Some(Drag::Start)
        } else if near(c.end) {
            Some(Drag::End)
        } else {
            None
        }
    }

    fn time_at(&self, p: Point<Pixels>, edit: &EditList) -> f64 {
        self.geo().x2t(p.x.into()).clamp(0.0, edit.duration)
    }

    /// The left button went down at `p`. Returns where the video has to move to.
    pub fn mouse_down(&mut self, p: Point<Pixels>, clicks: usize, edit: &mut EditList) -> Option<f64> {
        if self.renaming.is_some() {
            return None;
        }
        self.clamp_selection(edit);
        let t = self.time_at(p, edit);
        let clip = if p.y >= self.geo().strip().top() { edit.clip_index_at(t) } else { None };
        if let (2, Some(i)) = (clicks, clip) {
            self.start_rename(i, edit);
            return None;
        }
        if let Some(edge) = self.edge_at(p, edit) {
            self.drag = Some(edge);
            edit.begin_edit();
            return None;
        }
        if let Some(i) = clip {
            self.selected = i;
        }
        self.drag = Some(Drag::Head);
        Some(t)
    }

    /// The mouse moved with the button down. Returns where the video has to move to.
    pub fn mouse_drag(&mut self, p: Point<Pixels>, edit: &mut EditList) -> Option<f64> {
        let t = self.time_at(p, edit);
        match self.drag? {
            Drag::Head => Some(t),
            Drag::Start => Some(edit.set_start(self.selected, t)),
            Drag::End => Some(edit.set_end(self.selected, t)),
        }
    }

    /// The button was released. True if an edge moved (one undo step was recorded).
    pub fn mouse_up(&mut self, edit: &mut EditList) -> bool {
        matches!(self.drag.take(), Some(Drag::Start | Drag::End)) && edit.end_edit()
    }

    /// The wheel zooms around the pointer; sideways, or with Shift, it moves the view.
    pub fn wheel(&mut self, p: Point<Pixels>, delta: ScrollDelta, shift: bool, duration: f64) {
        if self.renaming.is_some() {
            return;
        }
        let (x, y) = match delta {
            ScrollDelta::Lines(d) => (d.x * NOTCH, d.y * NOTCH),
            ScrollDelta::Pixels(d) => (d.x.into(), d.y.into()),
        };
        let sideways = shift || x.abs() > y.abs();
        let d = if x.abs() > y.abs() { x } else { y };
        if sideways {
            self.set_view(self.view_start - self.span * 0.1 * (d / NOTCH) as f64, None, duration);
            return;
        }
        // Zoom in proportion, so a trackpad (many small steps) is as fast as a wheel (few big ones).
        self.scrolled += d;
        if self.scrolled.abs() < 1.0 {
            return;
        }
        let notches = (std::mem::take(&mut self.scrolled) / NOTCH).clamp(-3.0, 3.0) as f64;
        let g = self.geo();
        let t0 = g.x2t(p.x.into());
        let span = (self.span * 0.8_f64.powf(notches)).clamp(2.0_f64.min(duration), duration);
        let frac = ((f32::from(p.x) - f32::from(g.rect.left())) / g.width().max(1.0)) as f64;
        self.set_view(t0 - frac * span, Some(span), duration);
    }

    /// The scrollbar: where its thumb starts and how wide it is, as fractions of the bar.
    pub fn thumb(&self, duration: f64) -> Option<(f32, f32)> {
        if self.span >= duration - 0.01 {
            return None;
        }
        Some(((self.view_start / duration) as f32, (self.span / duration) as f32))
    }

    /// Centre the view on this fraction (0..=1) of the video.
    pub fn center_on(&mut self, fraction: f32, duration: f64) {
        self.set_view(fraction as f64 * duration - self.span / 2.0, None, duration);
    }
}

// -------------------------------------------------------------------------------------------- drawing

struct ClipBox {
    start: f64,
    end: f64,
    label: String,
    named: bool,
}

/// Everything needed to paint one frame of the timeline.
struct Drawing {
    clips: Vec<ClipBox>,
    selected: usize,
    thumbs: Vec<Option<Arc<RenderImage>>>,
    duration: f64,
    playhead: f64,
}

/// Something that has a timeline and can be told what the mouse did on it.
pub trait Host: 'static + Sized {
    fn timeline(&mut self) -> Option<(&mut TimelineState, &mut EditList)>;
    fn seek_to(&mut self, t: f64, cx: &mut gpui::Context<Self>);
}

/// The timeline as an element. The mouse is followed in the whole window while dragging.
pub fn element<H: Host>(host: Entity<H>, st: &TimelineState, edit: &EditList, playhead: f64) -> impl IntoElement {
    let drawing = Drawing {
        clips: edit
            .clips
            .iter()
            .enumerate()
            .map(|(i, c)| ClipBox { start: c.start, end: c.end, label: clip_label(edit, i), named: !c.name.is_empty() })
            .collect(),
        selected: st.selected,
        thumbs: st.thumbs.clone(),
        duration: edit.duration,
        playhead,
    };
    let (view_start, span) = (st.view_start, st.span);
    let measured = host.clone();
    canvas(
        move |bounds, window, cx| {
            measured.update(cx, |h, _| {
                if let Some((st, _)) = h.timeline() {
                    st.rect = bounds;
                }
            });
            window.insert_hitbox(bounds, HitboxBehavior::Normal)
        },
        move |bounds, hitbox: Hitbox, window, cx| {
            drawing.paint(&Geo { rect: bounds, view_start, span }, window, cx);
            let over_edge = host.update(cx, |h, _| {
                h.timeline().is_some_and(|(st, edit)| match st.drag {
                    Some(d) => d != Drag::Head,
                    None => st.edge_at(window.mouse_position(), edit).is_some(),
                })
            });
            if over_edge {
                window.set_cursor_style(CursorStyle::ResizeLeftRight, &hitbox);
            }
            listen(host, hitbox, window);
        },
    )
    .w_full()
    .h(px(HEIGHT))
}

fn listen<H: Host>(host: Entity<H>, hitbox: Hitbox, window: &mut Window) {
    let (h, hit) = (host.clone(), hitbox.clone());
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && hit.is_hovered(window) {
            h.update(cx, |h, cx| {
                let to = h.timeline().and_then(|(st, edit)| st.mouse_down(e.position, e.click_count, edit));
                if let Some(t) = to {
                    h.seek_to(t, cx);
                }
                cx.notify();
            });
        }
    });
    let (h, hit) = (host.clone(), hitbox.clone());
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        let hovered = hit.is_hovered(window);
        h.update(cx, |h, cx| {
            let to = h.timeline().and_then(|(st, edit)| if e.dragging() { st.mouse_drag(e.position, edit) } else { None });
            if let Some(t) = to {
                h.seek_to(t, cx);
            }
            if to.is_some() || hovered {
                cx.notify(); // the cursor changes over the edges
            }
        });
    });
    let h = host.clone();
    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
            h.update(cx, |h, cx| {
                if let Some((st, edit)) = h.timeline() {
                    if st.drag.is_some() {
                        st.mouse_up(edit);
                        cx.notify();
                    }
                }
            });
        }
    });
    window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
            host.update(cx, |h, cx| {
                if let Some((st, edit)) = h.timeline() {
                    st.wheel(e.position, e.delta, e.modifiers.shift, edit.duration);
                    cx.notify();
                }
            });
        }
    });
}

fn shape(text: impl Into<SharedString>, font_size: f32, color: Hsla, window: &Window) -> ShapedLine {
    let text = text.into();
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(text, px(font_size), &[run], None)
}

impl Drawing {
    fn paint(&self, g: &Geo, window: &mut Window, cx: &mut App) {
        clipped(g.rect, window, |window| {
            window.paint_quad(fill(g.rect, gray(0x1b)));
            paint_ruler(g, window, cx);
            window.paint_quad(fill(g.strip(), gray(0x2a)));
            // each layer is painted over the one before it
            window.paint_layer(|window| self.paint_thumbs(g, window));
            window.paint_layer(|window| self.paint_shade(g, window));
            window.paint_layer(|window| self.paint_clips(g, window, cx));
            window.paint_layer(|window| self.paint_playhead(g, window));
        });
    }

    fn paint_thumbs(&self, g: &Geo, window: &mut Window) {
        let slot = self.duration / N_THUMBS as f64;
        for (i, image) in self.thumbs.iter().enumerate() {
            let Some(image) = image else { continue };
            let dest = g.in_strip(g.t2x(i as f64 * slot), g.t2x((i + 1) as f64 * slot));
            if !dest.intersects(&g.rect) {
                continue;
            }
            // centered crop if the slot is narrower than the image, to avoid distortion
            let pixels = image.size(0);
            let natural = STRIP_H * pixels.width.0 as f32 / pixels.height.0.max(1) as f32;
            let w = f32::from(dest.size.width);
            let whole = if w < natural {
                Bounds::new(point(dest.left() - px((natural - w) / 2.0), dest.top()), size(px(natural), px(STRIP_H)))
            } else {
                dest
            };
            let _ = window.paint_image(dest, whole, px(0.).into(), image.clone(), 0, false);
        }
    }

    /// Outside the clips: darkened.
    fn paint_shade(&self, g: &Geo, window: &mut Window) {
        let mut cursor = 0.0;
        for (start, end) in self.clips.iter().map(|c| (c.start, c.end)).chain([(self.duration, self.duration)]) {
            if start > cursor {
                window.paint_quad(fill(g.in_strip(g.t2x(cursor), g.t2x(start)), shade(0.72)));
            }
            cursor = end;
        }
    }

    fn paint_clips(&self, g: &Geo, window: &mut Window, cx: &mut App) {
        for (i, c) in self.clips.iter().enumerate() {
            let r = g.in_strip(g.t2x(c.start), g.t2x(c.end));
            let sel = i == self.selected;
            let (width, color) = if sel { (3.0, yellow()) } else { (1.5, rgb(0x9a8a3a).into()) };
            window.paint_quad(quad(r, px(0.), gpui::transparent_black(), px(width), color, BorderStyle::default()));
            paint_label(c, sel, r, g.rect, window, cx);
            if sel {
                for x in [r.left(), r.right() - px(HANDLE)] {
                    let handle = Bounds::new(point(x, r.top()), size(px(HANDLE), r.size.height));
                    window.paint_quad(fill(handle, yellow()).corner_radii(px(2.)));
                    let grip =
                        Bounds::new(point(x + px(HANDLE / 2.0 - 0.75), r.top() + px(20.)), size(px(1.5), px(STRIP_H - 40.0)));
                    window.paint_quad(fill(grip, gray(0x22)));
                }
            }
        }
    }

    fn paint_playhead(&self, g: &Geo, window: &mut Window) {
        let x = px(g.t2x(self.playhead));
        let red = rgb(0xff4040);
        let top = g.rect.top() + px(RULER_H);
        window.paint_quad(fill(Bounds::from_corners(point(x - px(1.), top - px(4.)), point(x + px(1.), g.rect.bottom())), red));
        let mut head = PathBuilder::fill();
        head.move_to(point(x - px(6.), top - px(12.)));
        head.line_to(point(x + px(6.), top - px(12.)));
        head.line_to(point(x, top - px(2.)));
        head.close();
        if let Ok(path) = head.build() {
            window.paint_path(path, red);
        }
    }
}

fn paint_ruler(g: &Geo, window: &mut Window, cx: &mut App) {
    let steps = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0];
    let want = g.span / (g.width() as f64 / 90.0).max(1.0);
    let step = steps.iter().copied().find(|s| *s >= want).unwrap_or(7200.0);
    let mut t = (g.view_start / step).floor() * step;
    while t <= g.view_start + g.span {
        let x = px(g.t2x(t));
        window.paint_quad(fill(Bounds::new(point(x, g.rect.top() + px(RULER_H - 6.0)), size(px(1.), px(5.))), gray(170)));
        let text = shape(fmt_time(t, false), 10.0, gray(170), window);
        let _ = text.paint(point(x + px(3.), g.rect.top() + px(1.)), px(14.), TextAlign::Left, None, window, cx);
        t += step;
    }
}

fn paint_label(c: &ClipBox, selected: bool, clip: Bounds<Pixels>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let left = clip.left().max(bounds.left()) + px(HANDLE + 4.0);
    let room = clip.right().min(bounds.right()) - left - px(HANDLE + 4.0);
    if room < px(36.) {
        return;
    }
    let color = if c.named || selected { gpui::white() } else { gray(0xcf) };
    // cut short with "…" if it does not fit
    let mut kept: Vec<char> = c.label.chars().collect();
    let mut line = shape(c.label.clone(), 12.5, color, window);
    while line.width() > room - px(12.) && kept.len() > 1 {
        kept.pop();
        let short: String = kept.iter().collect();
        line = shape(format!("{}…", short.trim_end()), 12.5, color, window);
    }
    let pill = Bounds::new(point(left, clip.top() + px(6.)), size(line.width() + px(12.), px(20.)));
    window.paint_quad(fill(pill, shade(0.67)).corner_radii(px(4.)));
    let _ = line.paint(pill.origin + point(px(6.), px(1.)), px(18.), TextAlign::Left, None, window, cx);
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

    // ---- the mouse, on a timeline 1000 points wide

    fn rig(duration: f64, split_at: &[f64]) -> (TimelineState, EditList) {
        let mut edit = EditList::new(duration);
        for t in split_at {
            edit.split(*t);
        }
        let mut st = TimelineState::new(duration);
        st.rect = Bounds::new(point(px(10.), px(20.)), size(px(1000.), px(HEIGHT)));
        (st, edit)
    }

    /// Window position of time `t` (seconds), in the middle of the strip.
    fn at(st: &TimelineState, t: f64) -> Point<Pixels> {
        point(px(st.geo().t2x(t)), st.rect.top() + px(RULER_H + STRIP_H / 2.0))
    }

    #[test]
    fn clicking_a_clip_selects_it_and_moves_the_playhead() {
        let (mut st, mut edit) = rig(100.0, &[30.0, 60.0]);
        let t = st.mouse_down(at(&st, 45.0), 1, &mut edit).expect("a seek was requested");
        assert_eq!(st.selected, 1);
        assert!((t - 45.0).abs() < 0.01, "seek went to {t}");
        // dragging moves the playhead along, also outside the timeline
        let t = st.mouse_drag(at(&st, 50.0), &mut edit).unwrap();
        assert!((t - 50.0).abs() < 0.01);
        assert_eq!(st.mouse_drag(point(px(5000.), px(0.)), &mut edit), Some(100.0));
        assert!(!st.mouse_up(&mut edit), "moving the playhead is not an edit");
        assert_eq!(st.mouse_drag(at(&st, 10.0), &mut edit), None, "nothing moves once released");
    }

    #[test]
    fn dragging_the_edge_of_the_selected_clip_trims_it_and_records_one_undo_step() {
        let (mut st, mut edit) = rig(100.0, &[30.0, 60.0]);
        st.selected = 2; // the last clip, 60..100
        assert_eq!(st.mouse_down(at(&st, 60.0), 1, &mut edit), None);
        st.mouse_drag(at(&st, 67.0), &mut edit);
        st.mouse_drag(at(&st, 75.0), &mut edit);
        assert!(st.mouse_up(&mut edit), "an undo step was recorded");
        let c = &edit.clips[2];
        assert!((c.start - 75.0).abs() < 0.01, "the clip now starts at {}", c.start);
        assert_eq!(c.end, 100.0);
        assert_eq!(edit.clips[1].end, 60.0, "the neighbour must not move");
        assert!(edit.undo());
        assert_eq!(edit.clips[2].start, 60.0, "exactly one undo step");
    }

    #[test]
    fn double_click_starts_renaming_a_clip() {
        let (mut st, mut edit) = rig(100.0, &[50.0]);
        let p = at(&st, 75.0);
        st.mouse_down(p, 1, &mut edit);
        st.mouse_up(&mut edit);
        st.mouse_down(p, 2, &mut edit);
        assert_eq!(st.renaming.as_ref().map(|r| r.index), Some(1));
        // on the ruler a double click only moves the playhead
        st.renaming = None;
        st.mouse_down(point(p.x, st.rect.top() + px(3.)), 2, &mut edit);
        assert!(st.renaming.is_none());
    }

    #[test]
    fn the_wheel_zooms_around_the_pointer() {
        let (mut st, _) = rig(100.0, &[]);
        let p = at(&st, 25.0);
        st.wheel(p, ScrollDelta::Lines(point(0.0, 1.0)), false, 100.0);
        assert!((st.span - 80.0).abs() < 0.01, "one notch shows 80% of what there was: {}", st.span);
        assert!((st.geo().x2t(p.x.into()) - 25.0).abs() < 0.01, "the time under the pointer stays where it was");
        // the same distance on a trackpad, in small steps, zooms the same
        let (mut pad, _) = rig(100.0, &[]);
        for _ in 0..20 {
            pad.wheel(p, ScrollDelta::Pixels(point(px(0.), px(NOTCH / 20.0))), false, 100.0);
        }
        assert!((pad.span - st.span).abs() < 0.1, "{} and {}", pad.span, st.span);
    }

    #[test]
    fn shift_and_the_wheel_move_the_view() {
        let (mut st, _) = rig(100.0, &[]);
        st.set_view(40.0, Some(20.0), 100.0);
        st.wheel(at(&st, 50.0), ScrollDelta::Lines(point(0.0, -1.0)), true, 100.0);
        assert_eq!((st.view_start, st.span), (42.0, 20.0));
    }

    #[test]
    fn the_scrollbar_only_exists_when_zoomed_in() {
        let (mut st, _) = rig(100.0, &[]);
        assert_eq!(st.thumb(100.0), None);
        st.set_view(40.0, Some(20.0), 100.0);
        assert_eq!(st.thumb(100.0), Some((0.4, 0.2)));
        st.center_on(0.9, 100.0);
        assert!((st.view_start - 80.0).abs() < 1e-4, "it stops at the end: {}", st.view_start);
    }
}
