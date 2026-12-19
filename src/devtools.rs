//! Development helpers, only built with `--features screenshot`.
//!
//! `RECWIND_SCREENSHOT=out.png` saves a screenshot of the window after a few seconds and exits.
//! `RECWIND_SCREENSHOT_FRAMES=n` takes it at frame `n` instead, for things that load slowly (thumbnails).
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
    /// the frame to take the screenshot at
    take_at: u32,
    frames: u32,
    requested: bool,
}

impl Dev {
    pub fn from_env() -> Self {
        let demo = std::env::var("RECWIND_DEMO").is_ok();
        let take_at = std::env::var("RECWIND_SCREENSHOT_FRAMES").ok().and_then(|n| n.parse().ok());
        Dev {
            path: std::env::var("RECWIND_SCREENSHOT").ok(),
            demo,
            take_at: take_at.unwrap_or(if demo { 280 } else { 220 }),
            dialog: std::env::var("RECWIND_DIALOG").ok(),
            frames: 0,
            requested: false,
        }
    }

    pub fn step(&mut self, ctx: &Context) -> Option<Step> {
        let path = self.path.clone()?;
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
        if self.frames == self.take_at && !self.requested {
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
