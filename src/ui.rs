//! Shared look and building blocks: the style, buttons, dialogs and tabs, so every screen is consistent.

use crate::icons::icon_image;
use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, FontFamily, FontId, Frame, Id, Key, Layout, Margin, Response, RichText,
    TextStyle, Ui, Vec2,
};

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

/// A tab of the main window: icon and text, filled when it is the current one.
pub fn tab(ui: &mut Ui, icon: &str, text: &str, selected: bool, enabled: bool, tooltip: &str) -> Response {
    let color = if selected { Color32::WHITE } else { ui.visuals().text_color() };
    let img = icon_image(icon, color).fit_to_exact_size(Vec2::splat(16.0));
    let mut b = egui::Button::image_and_text(img, label_text(text).color(color)).min_size(Vec2::new(0.0, 28.0));
    if selected {
        b = b.fill(ACCENT);
    } else {
        b = b.fill(Color32::TRANSPARENT);
    }
    let r = ui.add_enabled(enabled, b);
    if tooltip.is_empty() {
        r
    } else {
        r.on_hover_text(tooltip).on_disabled_hover_text(tooltip)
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
