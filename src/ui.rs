//! Shared look and building blocks: the style, buttons, dialogs and tabs, so every screen is consistent.

use crate::i18n::tr;
use crate::icons::icon;
use crate::quality::Quality;
use gpui::{
    canvas, deferred, div, fill, point, prelude::*, px, rgb, size, AnyElement, AnyView, App, Bounds, BoxShadow, ClickEvent,
    ContentMask, Div, FontWeight, Hsla, IntoElement, ObjectFit, Pixels, RenderImage, Role, ScrollHandle, SharedString, Stateful,
    Toggled, Window, WindowAppearance,
};
use std::sync::Arc;

/// The name of a quality profile.
pub fn quality_label(q: Quality) -> &'static str {
    match q {
        Quality::High => tr("High"),
        Quality::Medium => tr("Medium"),
        Quality::Low => tr("Low"),
        Quality::Custom => tr("Custom"),
    }
}

/// One line saying what a quality profile is for. The sizes are measured on real captures.
pub fn quality_hint(q: Quality) -> &'static str {
    match q {
        Quality::High => tr("Best quality, large files. For archiving."),
        Quality::Medium => tr("Very good quality, about half the size of High."),
        Quality::Low => tr("Small files, about a quarter of High or less. Softens the noise a little."),
        Quality::Custom => tr("Your own ffmpeg encoding options."),
    }
}

/// A file size for people: `812 KB`, `245.3 MB`, `1.25 GB`.
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * 100.0 {
        format!("{:.1} MB", b / (KB * KB))
    } else if b < KB * KB * KB {
        format!("{:.0} MB", b / (KB * KB))
    } else {
        format!("{:.2} GB", b / (KB * KB * KB))
    }
}

/// The colours of the interface, which follow the light or dark look of the system.
#[derive(Clone, Copy)]
pub struct Theme {
    pub panel: Hsla,
    pub raised: Hsla,
    pub field: Hsla,
    pub border: Hsla,
    pub button: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub text: Hsla,
    pub weak: Hsla,
}

pub fn theme(window: &Window) -> Theme {
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    match window.appearance() {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Theme {
            panel: c(0x1f1f21),
            raised: c(0x2a2a2d),
            field: c(0x141415),
            border: c(0x434347),
            button: c(0x3a3a3e),
            hover: c(0x4a4a4f),
            active: c(0x5a5a60),
            text: c(0xdededf),
            weak: c(0x9a9aa0),
        },
        _ => Theme {
            panel: c(0xf6f6f7),
            raised: c(0xebebed),
            field: c(0xffffff),
            border: c(0xc6c6cb),
            button: c(0xe0e0e4),
            hover: c(0xd2d2d7),
            active: c(0xc2c2c9),
            text: c(0x2a2a2d),
            weak: c(0x6d6d74),
        },
    }
}

/// The colour of the main action of a screen.
pub fn accent() -> Hsla {
    rgb(0x2f6fed).into()
}

/// Recording, and text for something that must be fixed before saving.
pub fn red() -> Hsla {
    rgb(0xe5484d).into()
}

/// Amber, used for "paused".
pub fn amber() -> Hsla {
    rgb(0xf5a623).into()
}

pub fn white() -> Hsla {
    gpui::white()
}

pub fn shade(alpha: f32) -> Hsla {
    gpui::black().opacity(alpha)
}

/// A monospaced font that comes with the system.
pub const MONO: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else if cfg!(windows) {
    "Consolas"
} else {
    "DejaVu Sans Mono"
};

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let t = theme(window);
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(t.border)
            .bg(t.raised)
            .text_color(t.text)
            .text_size(px(13.))
            .child(self.0.clone())
    }
}

pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

/// What all the buttons share: how they react, and their name for screen readers and tests.
fn clickable(
    label: impl Into<SharedString>,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    let selector = format!("button:{label}");
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(6.))
        .text_size(px(14.5))
        .whitespace_nowrap()
        .when(enabled, |d| d.on_click(on_click))
}

/// The main action of a dialog or screen: filled with the accent colour.
pub fn primary_button(
    text: &'static str,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    clickable(text, enabled, on_click)
        .h(px(32.))
        .min_w(px(96.))
        .px(px(14.))
        .bg(accent())
        .text_color(white())
        .font_weight(FontWeight::SEMIBOLD)
        .when_else(enabled, |d| d.hover(|s| s.bg(accent().opacity(0.85))), |d| d.opacity(0.4))
        .child(text)
}

/// A plain button of the same size, for the other choices.
pub fn secondary_button(
    text: &'static str,
    t: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (hover, active) = (t.hover, t.active);
    clickable(text, true, on_click)
        .h(px(32.))
        .min_w(px(96.))
        .px(px(14.))
        .bg(t.button)
        .text_color(t.text)
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(active))
        .child(text)
}

/// One of a row of buttons where one is chosen (the video standard, the quality...).
pub fn choice(
    text: &'static str,
    on: bool,
    width: f32,
    t: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = t.hover;
    clickable(text, true, on_click)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .h(px(30.))
        .min_w(px(width))
        .px(px(14.))
        .when_else(on, |d| d.bg(accent()).text_color(white()), |d| d.bg(t.button).text_color(t.text).hover(move |s| s.bg(hover)))
        .child(text)
}

/// A flat, icon-only button with a tooltip. `color` overrides the theme color (e.g. red for record).
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    name: &str,
    size: f32,
    color: Option<Hsla>,
    enabled: bool,
    tip: impl Into<SharedString>,
    t: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let tip = tip.into();
    let (hover, active) = (t.hover, t.active);
    let color = color.unwrap_or(t.text);
    // an icon has no text: the tooltip is also its accessible name (screen readers, and the tests)
    clickable(tip.clone(), enabled, on_click)
        .size(px(size + 12.))
        .when(enabled, |d| d.hover(move |s| s.bg(hover)).active(move |s| s.bg(active)))
        .tooltip(tooltip(tip))
        .child(icon(name, size, if enabled { color } else { color.opacity(0.35) }))
}

/// A button with an icon and text.
pub fn icon_text_button(
    name: &str,
    text: &'static str,
    primary: bool,
    t: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let color = if primary { white() } else { t.text };
    let hover = if primary { accent().opacity(0.85) } else { t.hover };
    clickable(text, true, on_click)
        .h(px(if primary { 32. } else { 30. }))
        .px(px(14.))
        .bg(if primary { accent() } else { t.button })
        .text_color(color)
        .when(primary, |d| d.font_weight(FontWeight::SEMIBOLD))
        .hover(move |s| s.bg(hover))
        .child(icon(name, 17., color))
        .child(text)
}

/// A tab of the main window: icon and text, filled when it is the current one. `dim` greys it out but
/// keeps it clickable (the Editor tab with nothing open: clicking it asks for a video). `badge` puts a
/// small coloured dot on the tab (the recording indicator).
#[allow(clippy::too_many_arguments)]
pub fn tab(
    name: &str,
    text: &'static str,
    selected: bool,
    dim: bool,
    badge: Option<Hsla>,
    tip: &'static str,
    t: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let color = match (selected, dim) {
        (true, _) => white(),
        (_, true) => t.text.opacity(0.55),
        _ => t.text,
    };
    let hover = t.hover;
    clickable(text, true, on_click)
        .relative()
        .h(px(30.))
        .px(px(14.))
        .text_color(color)
        .when_else(selected, |d| d.bg(accent()), |d| d.hover(move |s| s.bg(hover)))
        .when(!tip.is_empty(), |d| d.tooltip(tooltip(tip)))
        .child(icon(name, 16., color))
        .child(text)
        .children(badge.map(|c| {
            div().absolute().top(px(3.)).right(px(3.)).size(px(9.)).rounded_full().border_1().border_color(shade(0.5)).bg(c)
        }))
}

/// A box to tick. Clicking its text works too.
pub fn checkbox(
    label: impl Into<SharedString>,
    text: Option<&'static str>,
    on: bool,
    t: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let mark = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(18.))
        .rounded(px(4.))
        .border_1()
        .border_color(if on { accent() } else { t.border })
        .bg(if on { accent() } else { t.field })
        .when(on, |d| d.child(icon("check", 14., white())));
    clickable(label, true, on_click)
        .role(Role::CheckBox)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .justify_start()
        .child(mark)
        .children(text)
}

/// One of a list where one is chosen.
pub fn radio(
    text: &'static str,
    on: bool,
    t: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let mark = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(18.))
        .rounded_full()
        .border_1()
        .border_color(if on { accent() } else { t.border })
        .bg(t.field)
        .when(on, |d| d.child(div().size(px(10.)).rounded_full().bg(accent())));
    clickable(text, true, on_click)
        .role(Role::RadioButton)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .justify_start()
        .child(mark)
        .child(text)
}

type Choose = Arc<dyn Fn(Option<usize>, &mut Window, &mut App)>;

/// A drop-down list. `choose` gets the option clicked, or None when only the list opens or closes.
pub fn select(
    id: &'static str,
    shown: SharedString,
    options: Vec<SharedString>,
    open: bool,
    t: &Theme,
    choose: impl Fn(Option<usize>, &mut Window, &mut App) + 'static,
) -> Div {
    let choose: Choose = Arc::new(choose);
    let (toggle, outside) = (choose.clone(), choose.clone());
    let hover = t.hover;
    let list = open.then(|| {
        let rows = options.into_iter().enumerate().map(|(i, text)| {
            let choose = choose.clone();
            clickable(text.clone(), true, move |_, window, cx| choose(Some(i), window, cx))
                .role(Role::ListBoxOption)
                .justify_start()
                .min_h(px(28.))
                .px(px(8.))
                .hover(move |s| s.bg(hover))
                .child(text)
        });
        let list = div()
            .id(id)
            .absolute()
            .top(px(34.))
            .left_0()
            .min_w_full()
            .max_h(px(240.))
            .overflow_y_scroll()
            .occlude()
            .p(px(4.))
            .rounded(px(8.))
            .border_1()
            .border_color(t.border)
            .bg(t.raised)
            .shadow(shadow())
            .on_mouse_down_out(move |_, window, cx| outside(None, window, cx))
            .children(rows);
        deferred(list).with_priority(2)
    });
    let selector = format!("select:{id}");
    div()
        .relative()
        .child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .role(Role::ComboBox)
                .aria_value(shown.clone())
                .aria_expanded(open)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .h(px(30.))
                .px(px(10.))
                .rounded(px(6.))
                .bg(t.button)
                .text_size(px(14.5))
                .hover(move |s| s.bg(hover))
                // with the list open, the mouse press outside it has already closed it
                .when(!open, |d| d.on_click(move |_, window, cx| toggle(None, window, cx)))
                .child(div().flex_1().min_w_0().truncate().child(shown))
                .child(icon("chevron", 14., t.weak)),
        )
        .children(list)
}

fn shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: shade(0.35),
        offset: gpui::point(px(0.), px(6.)),
        blur_radius: px(24.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// A modal dialog with a heading and room around its content. It covers the window, so nothing behind
/// it can be clicked.
pub fn dialog(title: &'static str, width: f32, t: &Theme, content: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    let card = div()
        .debug_selector(move || format!("dialog:{title}"))
        .flex()
        .flex_col()
        .gap(px(8.))
        .w(px(width))
        .max_w_full()
        .max_h_full()
        .p(px(22.))
        .rounded(px(12.))
        .border_1()
        .border_color(t.border)
        .bg(t.panel)
        .shadow(shadow())
        .child(div().flex_none().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .children(content);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .p(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .bg(shade(0.45))
        .child(card)
        .into_any_element()
}

/// The buttons at the bottom of a dialog, on the right.
pub fn button_row(buttons: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    div().flex().flex_none().justify_end().gap(px(10.)).pt(px(8.)).children(buttons).into_any_element()
}

/// A small heading above a group of controls.
pub fn section(text: &'static str) -> Div {
    div().flex_none().pt(px(6.)).text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(text)
}

/// A line of explanation in a softer colour.
pub fn note(text: impl Into<SharedString>, t: &Theme) -> Div {
    div().text_size(px(13.)).text_color(t.weak).child(text.into())
}

/// Something that must be fixed before saving.
pub fn problem(text: &'static str) -> Div {
    div().debug_selector(move || format!("problem:{text}")).text_size(px(13.)).text_color(red()).child(text)
}

pub fn row() -> Div {
    div().flex().items_center().gap(px(10.))
}

/// The video picture: as big as it fits, centred on black.
pub fn picture(image: Option<Arc<RenderImage>>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            window.paint_quad(fill(bounds, gpui::black()));
            if let Some(image) = image {
                let dest = ObjectFit::Contain.get_bounds(bounds, image.size(0));
                let _ = window.paint_image(dest, dest, px(0.).into(), image, 0, false);
            }
        },
    )
    .size_full()
}

/// The bar on the right of something that scrolls: it shows that there is more below. It goes next to
/// the scrolling element, in a parent that is `relative`.
pub fn scroll_mark(handle: &ScrollHandle, t: &Theme) -> impl IntoElement {
    let (handle, color) = (handle.clone(), t.active);
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let hidden = f32::from(handle.max_offset().y);
            if hidden < 1.0 {
                return;
            }
            let room = f32::from(b.size.height);
            let length = (room * room / (room + hidden)).max(24.0);
            let scrolled = (-f32::from(handle.offset().y) / hidden).clamp(0.0, 1.0);
            let top = b.top() + px((room - length) * scrolled);
            let bar = Bounds::new(point(b.right() - px(5.0), top), size(px(5.0), px(length)));
            window.paint_quad(fill(bar, color).corner_radii(px(2.5)));
        },
    )
    .absolute()
    .inset_0()
}

/// Paint `f` without going out of `bounds`.
pub fn clipped<R>(bounds: Bounds<Pixels>, window: &mut Window, f: impl FnOnce(&mut Window) -> R) -> R {
    window.with_content_mask(Some(ContentMask { bounds }), f)
}

/// A frame from ffmpeg (RGB) as a GPUI image (BGRA).
pub fn image_from_rgb(width: usize, height: usize, rgb: &[u8]) -> Option<Arc<RenderImage>> {
    let mut bgra = Vec::with_capacity(width * height * 4);
    for [r, g, b] in rgb.as_chunks::<3>().0 {
        bgra.extend_from_slice(&[*b, *g, *r, 255]);
    }
    let buffer = image::RgbaImage::from_raw(width as u32, height as u32, bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// The newest frame of a video. Each frame is a new image for GPUI, so the one before it has to be
/// dropped by hand or its texture would stay in video memory.
#[derive(Default)]
pub struct Picture(Option<Arc<RenderImage>>);

impl Picture {
    pub fn set(&mut self, frame: &crate::capture::Frame, cx: &mut App) {
        self.replace(image_from_rgb(frame.width, frame.height, &frame.rgb), cx);
    }

    pub fn clear(&mut self, cx: &mut App) {
        self.replace(None, cx);
    }

    fn replace(&mut self, image: Option<Arc<RenderImage>>, cx: &mut App) {
        if let Some(old) = std::mem::replace(&mut self.0, image) {
            cx.drop_image(old, None);
        }
    }

    pub fn image(&self) -> Option<Arc<RenderImage>> {
        self.0.clone()
    }
}

/// Makes a progress bar glide towards the real value instead of jumping each time a new value arrives.
/// It never goes backwards, and once the real value is 100% it finishes the last stretch quickly.
#[derive(Default)]
pub struct SmoothBar {
    shown: f32,
}

impl SmoothBar {
    /// Move towards `target` (0..=1) over `dt` seconds and return what to draw.
    pub fn step(&mut self, target: f32, dt: f32) -> f32 {
        let target = target.clamp(0.0, 1.0);
        if target > self.shown {
            // closes ~10% of the remaining gap per frame at 60 fps (never slower than 0.4 progress/s)
            let k = 1.0 - (-dt * 7.0).exp();
            let step = ((target - self.shown) * k).max(dt * 0.4).min(target - self.shown);
            self.shown += step;
        }
        if target >= 1.0 && 1.0 - self.shown < 0.004 {
            self.shown = 1.0;
        }
        self.shown
    }

    /// What is being drawn now.
    pub fn value(&self) -> f32 {
        self.shown
    }

    /// True once the bar is full.
    pub fn full(&self) -> bool {
        self.shown >= 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the bar at 60 fps while the real value only changes every `every` frames, like ffmpeg's reports.
    fn run(reports: &[f32], every: usize) -> Vec<f32> {
        let mut bar = SmoothBar::default();
        let mut drawn = vec![];
        for (i, target) in reports.iter().enumerate() {
            for _ in 0..every {
                drawn.push(bar.step(*target, 1.0 / 60.0));
            }
            let _ = i;
        }
        drawn
    }

    #[test]
    fn glides_instead_of_jumping() {
        // the real value jumps 30% at a time, every half second (what a 0.5 s report period gives)
        let drawn = run(&[0.0, 0.3, 0.6, 0.9, 1.0], 30);
        let biggest = drawn.windows(2).map(|w| w[1] - w[0]).fold(0.0f32, f32::max);
        assert!(biggest < 0.05, "the bar moved {biggest} in one frame");
        assert!(drawn.windows(2).all(|w| w[1] >= w[0]), "it must never go backwards");
        assert!(drawn.last().copied() == Some(1.0), "it must reach 100%: {:?}", drawn.last());
    }

    #[test]
    fn never_runs_ahead_of_the_real_value() {
        let drawn = run(&[0.2, 0.2, 0.2], 60);
        assert!(drawn.iter().all(|v| *v <= 0.2 + 1e-6), "overshot: {:?}", drawn.iter().cloned().fold(0.0, f32::max));
        assert!(drawn.last().unwrap() > &0.15, "it should have caught up with 0.2 by then");
    }

    #[test]
    fn finishes_quickly_once_the_work_is_done() {
        let mut bar = SmoothBar::default();
        bar.step(0.5, 1.0 / 60.0);
        let mut frames = 0;
        while !bar.full() && frames < 600 {
            bar.step(1.0, 1.0 / 60.0);
            frames += 1;
        }
        assert!(bar.full() && frames < 60, "took {frames} frames (>1 s) to fill");
    }

    #[test]
    fn stands_still_when_there_is_nothing_to_do() {
        let mut bar = SmoothBar::default();
        assert_eq!(bar.step(0.0, 1.0 / 60.0), 0.0);
    }

    #[test]
    fn sizes_read_naturally() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(900), "900 B");
        assert_eq!(format_size(812 * 1024), "812 KB");
        assert_eq!(format_size(257_212_416), "245 MB");
        assert_eq!(format_size(30 * 1024 * 1024 + 300_000), "30.3 MB");
        assert_eq!(format_size(1_342_177_280), "1.25 GB");
        assert_eq!(format_size(13 * 1024 * 1024 * 1024), "13.00 GB");
    }
}
