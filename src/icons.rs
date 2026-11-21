//! Own SVG icons (line style, 24x24) that follow the light/dark theme colors.
//!
//! The SVG text is generated with the color baked in, and egui_extras renders it. The same icon set
//! as the Python version.

use eframe::egui::{self, Color32, Image, Response, Sense, Ui, Vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

pub const RED: Color32 = Color32::from_rgb(0xe5, 0x48, 0x4d);

/// The drawing of each icon. `{c}` is replaced by the color; filled shapes use `fill="{c}"`.
fn body(name: &str) -> &'static str {
    match name {
        "record" => r#"<circle cx="12" cy="12" r="7" fill="{c}" stroke="none"/>"#,
        "pause" => {
            r#"<rect x="6" y="5" width="4" height="14" rx="1" fill="{c}"/><rect x="14" y="5" width="4" height="14" rx="1" fill="{c}"/>"#
        }
        "stop" => r#"<rect x="6" y="6" width="12" height="12" rx="2" fill="{c}"/>"#,
        "play" => r#"<path d="M8 5v14l11-7z" fill="{c}"/>"#,
        "scissors" => {
            r#"<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M8.12 8.12 12 12"/><path d="M20 4 8.12 15.88"/><path d="M14.8 14.8 20 20"/>"#
        }
        "trash" => {
            r#"<path d="M3 6h18"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/><path d="M10 11v6M14 11v6"/>"#
        }
        "crop" => r#"<path d="M6 2v14a2 2 0 0 0 2 2h14"/><path d="M18 22V8a2 2 0 0 0-2-2H2"/>"#,
        "mark-in" => r#"<path d="M8 4H5v16h3"/><path d="M11 12h9"/><path d="m16 8 4 4-4 4"/>"#,
        "mark-out" => r#"<path d="M16 4h3v16h-3"/><path d="M13 12H4"/><path d="m8 8-4 4 4 4"/>"#,
        "export" => r#"<path d="M12 15V3"/><path d="m7 8 5-5 5 5"/><path d="M5 15v4a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-4"/>"#,
        "folder" => r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#,
        "file" => r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>"#,
        "clock" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#,
        "film" => {
            r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M7 3v18M17 3v18M3 8h4M3 12h18M3 16h4M17 8h4M17 16h4"/>"#
        }
        "undo" => r#"<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 0 11H11"/>"#,
        "redo" => r#"<path d="m15 14 5-5-5-5"/><path d="M20 9H9.5a5.5 5.5 0 0 0 0 11H13"/>"#,
        "pencil" => r#"<path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z"/>"#,
        "settings" => {
            r#"<path d="M4 6h10M18 6h2"/><path d="M4 12h4M12 12h8"/><path d="M4 18h12M20 18h0"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>"#
        }
        "cog" => {
            r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>"#
        }
        "open" => {
            r#"<path d="m6 14 1.45-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.55 6a2 2 0 0 1-1.94 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.93a2 2 0 0 1 1.66.9l.82 1.2a2 2 0 0 0 1.66.9H18a2 2 0 0 1 2 2v2"/>"#
        }
        "volume" => r#"<path d="M11 5 6 9H3v6h3l5 4z"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/><path d="M18.5 5.5a9 9 0 0 1 0 13"/>"#,
        "volume-off" => r#"<path d="M11 5 6 9H3v6h3l5 4z"/><path d="m16 9 5 6M21 9l-5 6"/>"#,
        "refresh" => r#"<path d="M21 12a9 9 0 1 1-3-6.7L21 8"/><path d="M21 3v5h-5"/>"#,
        "camera" => r#"<path d="M23 7l-7 5 7 5z"/><rect x="1" y="5" width="15" height="14" rx="2"/>"#,
        _ => "",
    }
}

/// Every icon, used by the tests to check each one has a drawing.
#[cfg(test)]
pub const ALL: [&str; 24] = [
    "record",
    "pause",
    "stop",
    "play",
    "scissors",
    "trash",
    "crop",
    "mark-in",
    "mark-out",
    "export",
    "folder",
    "file",
    "clock",
    "film",
    "undo",
    "redo",
    "pencil",
    "cog",
    "open",
    "volume",
    "volume-off",
    "camera",
    "browse",
    "refresh",
];

pub fn svg(name: &str, color: Color32) -> String {
    let name = if name == "browse" { "folder" } else { name };
    let hex = format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b());
    let drawing = body(name).replace("{c}", &hex);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="{hex}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{drawing}</svg>"#
    )
}

fn bytes(name: &str, color: Color32) -> Arc<[u8]> {
    type Cache = Mutex<HashMap<(String, [u8; 3]), Arc<[u8]>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let key = (name.to_string(), [color.r(), color.g(), color.b()]);
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    cache.entry(key).or_insert_with(|| Arc::from(svg(name, color).into_bytes())).clone()
}

pub fn icon_image(name: &str, color: Color32) -> Image<'static> {
    let uri = format!("bytes://icon/{name}/{:02x}{:02x}{:02x}.svg", color.r(), color.g(), color.b());
    Image::from_bytes(uri, bytes(name, color))
}

/// A flat, icon-only button with a tooltip. `color` overrides the theme color (e.g. red for record).
pub fn icon_button(ui: &mut Ui, name: &str, size: f32, color: Option<Color32>, enabled: bool, tooltip: &str) -> Response {
    let pad = 6.0;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size + 2.0 * pad), sense);
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        if enabled && response.hovered() {
            let bg = if response.is_pointer_button_down_on() {
                visuals.widgets.active.bg_fill
            } else {
                visuals.widgets.hovered.bg_fill
            };
            ui.painter().rect_filled(rect, 6.0, bg);
        }
        let base = color.unwrap_or_else(|| visuals.text_color());
        let c = if enabled { base } else { base.gamma_multiply(0.35) };
        icon_image(name, c).paint_at(ui, rect.shrink(pad));
    }
    // an icon has no text: the tooltip is also its accessible name (screen readers, and the tests)
    if !tooltip.is_empty() {
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, tooltip));
    }
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// Like `icon_button`, but shown as pressed when `on`.
pub fn icon_toggle(ui: &mut Ui, name: &str, size: f32, on: bool, tooltip: &str) -> Response {
    let r = icon_button(ui, name, size, None, true, tooltip);
    if on {
        ui.painter().rect_stroke(
            r.rect,
            6.0,
            egui::Stroke::new(1.0_f32, ui.visuals().widgets.hovered.bg_stroke.color),
            egui::StrokeKind::Inside,
        );
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_drawing() {
        for n in ALL {
            let s = svg(n, Color32::WHITE);
            assert!(s.contains("<svg") && s.len() > 150, "icon {n} is empty");
            assert!(!s.contains("{c}"), "icon {n} has an unresolved color");
        }
    }

    #[test]
    fn color_is_baked_in() {
        let s = svg("play", Color32::from_rgb(1, 2, 3));
        assert!(s.contains("#010203"));
    }
}
