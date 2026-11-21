//! Development helpers, only built with `--features screenshot`.
//!
//! `RECWIND_SCREENSHOT=out.png` saves a screenshot of the window after a few seconds and exits.
//! `RECWIND_DEMO=1` also sets up a small editing session first, so the editor looks populated.

use eframe::egui::{self, Context, UserData, ViewportCommand};

#[derive(PartialEq, Clone, Debug)]
pub enum Step {
    Demo,
    /// open a dialog by name ("export" or "settings"), or "close" to close the settings dialog
    Dialog(String),
}

pub struct Dev {
    path: Option<String>,
    demo: bool,
    dialog: Option<String>,
    frames: u32,
    requested: bool,
}

impl Dev {
    pub fn from_env() -> Self {
        Dev {
            path: std::env::var("RECWIND_SCREENSHOT").ok(),
            demo: std::env::var("RECWIND_DEMO").is_ok(),
            dialog: std::env::var("RECWIND_DIALOG").ok(),
            frames: 0,
            requested: false,
        }
    }

    pub fn step(&mut self, ctx: &Context) -> Option<Step> {
        let Some(path) = self.path.clone() else { return None };
        self.frames += 1;
        ctx.request_repaint();
        let mut out = None;
        if self.demo && self.frames == 150 {
            out = Some(Step::Demo);
        }
        if self.frames == 200 {
            if let Some(d) = self.dialog.clone() {
                out = Some(Step::Dialog(d));
            }
        }
        let take_at = if self.demo { 280 } else { 220 };
        if self.frames == take_at && !self.requested {
            self.requested = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::default()));
        }
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = shot {
            let mut buf = Vec::with_capacity(img.pixels.len() * 4);
            for p in &img.pixels {
                buf.extend_from_slice(&[p.r(), p.g(), p.b(), p.a()]);
            }
            if let Some(rgba) = image::RgbaImage::from_raw(img.width() as u32, img.height() as u32, buf) {
                let _ = rgba.save(&path);
            }
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        out
    }
}
