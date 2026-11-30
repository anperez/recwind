//! Shared look and building blocks: the style, buttons, dialogs and tabs, so every screen is consistent.

use crate::i18n::tr;
use crate::icons::icon_image;
use crate::quality::Quality;
use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, FontFamily, FontId, Frame, Id, Key, Layout, Margin, Response, RichText,
    TextStyle, Ui, Vec2,
};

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

/// The colour of the main action of a screen.
pub const ACCENT: Color32 = Color32::from_rgb(0x2f, 0x6f, 0xed);

/// A roomier look than egui's default: larger text, more space around controls, rounder corners.
pub fn apply_style(ctx: &Context) {
    ctx.global_style_mut(|s| {
        let fonts = [(TextStyle::Small, 12.5), (TextStyle::Body, 14.5), (TextStyle::Button, 14.5), (TextStyle::Heading, 20.0)];
        for (style, size) in fonts {
            s.text_styles.insert(style, FontId::new(size, FontFamily::Proportional));
        }
        s.text_styles.insert(TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace));
        s.spacing.item_spacing = Vec2::new(10.0, 8.0);
        s.spacing.button_padding = Vec2::new(14.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.menu_margin = Margin::same(8);
        let r = CornerRadius::same(6);
        let w = &mut s.visuals.widgets;
        for v in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            v.corner_radius = r;
        }
        s.visuals.window_corner_radius = CornerRadius::same(12);
    });
}

fn label_text(text: &str) -> RichText {
    RichText::new(text).size(14.5)
}

/// The main action of a dialog or screen: filled with the accent colour.
pub fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let b = egui::Button::new(label_text(text).strong().color(Color32::WHITE)).fill(ACCENT).min_size(Vec2::new(96.0, 32.0));
    ui.add_enabled(enabled, b)
}

/// A plain button of the same size, for the other choices.
pub fn secondary_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(label_text(text)).min_size(Vec2::new(96.0, 32.0)))
}

/// A modal dialog with a heading and room around its content.
pub fn dialog<R>(ctx: &Context, id: &str, title: &str, width: f32, content: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = Frame::popup(&ctx.global_style()).inner_margin(Margin::same(22));
    egui::Modal::new(Id::new(id))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.label(RichText::new(title).size(20.0).strong());
            ui.add_space(6.0);
            content(ui)
        })
        .inner
}

/// A small heading above a group of controls.
pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong().size(13.5));
}

/// A line of explanation in a softer colour.
pub fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak().size(13.0));
}

/// The buttons at the bottom of a dialog, on the right: `[secondary] [primary]`.
/// Returns `Some(true)` for the primary one and `Some(false)` for the other (also on Esc).
/// Enter confirms too, unless a text box is being edited.
pub fn button_row(ui: &mut Ui, secondary: &str, primary: &str, primary_enabled: bool) -> Option<bool> {
    ui.add_space(10.0);
    let mut answer = None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if primary_button(ui, primary, primary_enabled).clicked() {
            answer = Some(true);
        }
        if secondary_button(ui, secondary).clicked() {
            answer = Some(false);
        }
    });
    let (esc, enter) = ui.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
    if esc {
        answer = Some(false);
    } else if enter && primary_enabled && !ui.ctx().egui_wants_keyboard_input() {
        answer = Some(true);
    }
    answer
}

/// A dialog that only needs to be acknowledged. True when closed.
pub fn ok_row(ui: &mut Ui, text: &str) -> bool {
    ui.add_space(10.0);
    let mut done = false;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        done = primary_button(ui, text, true).clicked();
    });
    done || ui.input(|i| i.key_pressed(Key::Escape))
}

/// Red text for something that must be fixed before saving.
pub const ERROR: Color32 = Color32::from_rgb(0xe5, 0x48, 0x4d);

/// Amber, used for "paused".
pub const AMBER: Color32 = Color32::from_rgb(0xf5, 0xa6, 0x23);

/// A tab of the main window: icon and text, filled when it is the current one. `dim` greys it out but
/// keeps it clickable (the Editor tab with nothing open: clicking it asks for a video). `badge` puts a
/// small coloured dot on the tab (the recording indicator).
pub fn tab(ui: &mut Ui, icon: &str, text: &str, selected: bool, dim: bool, badge: Option<Color32>, tooltip: &str) -> Response {
    let color = if selected {
        Color32::WHITE
    } else if dim {
        ui.visuals().text_color().gamma_multiply(0.55)
    } else {
        ui.visuals().text_color()
    };
    let img = icon_image(icon, color).fit_to_exact_size(Vec2::splat(16.0));
    let mut b = egui::Button::image_and_text(img, label_text(text).color(color)).min_size(Vec2::new(0.0, 28.0));
    if selected {
        b = b.fill(ACCENT);
    } else {
        b = b.fill(Color32::TRANSPARENT);
    }
    let r = ui.add(b);
    if let Some(c) = badge {
        let at = r.rect.right_top() + Vec2::new(-7.0, 7.0);
        ui.painter().circle_filled(at, 4.5, c);
        ui.painter().circle_stroke(at, 4.5, egui::Stroke::new(1.0_f32, Color32::from_black_alpha(120)));
    }
    if tooltip.is_empty() {
        r
    } else {
        r.on_hover_text(tooltip)
    }
}

/// A button with an icon and text, filled with the accent colour (the main action of the editor).
pub fn primary_icon_button(ui: &mut Ui, icon: &str, text: &str, enabled: bool) -> Response {
    let img = icon_image(icon, Color32::WHITE).fit_to_exact_size(Vec2::splat(18.0));
    let b = egui::Button::image_and_text(img, label_text(text).strong().color(Color32::WHITE))
        .fill(ACCENT)
        .min_size(Vec2::new(0.0, 32.0));
    ui.add_enabled(enabled, b)
}

/// A button with an icon and text, with the normal look.
pub fn icon_text_button(ui: &mut Ui, icon: &str, text: &str, enabled: bool) -> Response {
    let img = icon_image(icon, ui.visuals().text_color()).fit_to_exact_size(Vec2::splat(16.0));
    ui.add_enabled(enabled, egui::Button::image_and_text(img, label_text(text)).min_size(Vec2::new(0.0, 28.0)))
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

    /// What is being drawn now (the tests read it).
    #[cfg(test)]
    pub fn value(&self) -> f32 {
        self.shown
    }

    /// True once the bar is full.
    pub fn full(&self) -> bool {
        self.shown >= 1.0
    }

    /// True while it still has to move to reach `target`.
    pub fn moving(&self, target: f32) -> bool {
        (target - self.shown).abs() > 0.001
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
        assert!(!bar.moving(0.0));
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
