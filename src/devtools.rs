//! Development helpers, only built with `--features screenshot`.
//!
//! `RECWIND_SCREENSHOT=out.png` saves a screenshot of the window after a few seconds and exits.
//! `RECWIND_SCREENSHOT_FRAMES=n` takes it after `n` frames (at 60 per second) instead, for things that
//! load slowly (thumbnails).
//! `RECWIND_DEMO=1` also sets up a small editing session first, so the editor looks populated.
//! `RECWIND_PICTURE=in.png` shows this picture on the capture screen, as if it came from the card.
//! `RECWIND_DIALOG=name` shows something first: see `App::dev_show` for the names.

use crate::app::{App, Cx};
use gpui::Window;
use std::time::Duration;

pub fn start(window: &Window, cx: &mut Cx) {
    let Ok(path) = std::env::var("RECWIND_SCREENSHOT") else { return };
    let demo = std::env::var("RECWIND_DEMO").is_ok();
    let dialog = std::env::var("RECWIND_DIALOG").ok();
    let frames = std::env::var("RECWIND_SCREENSHOT_FRAMES").ok().and_then(|n| n.parse::<u64>().ok());
    let total = Duration::from_millis(frames.unwrap_or(if demo { 280 } else { 220 }) * 1000 / 60);
    let settle = Duration::from_millis(1000).min(total);
    cx.spawn_in(window, async move |app, cx| {
        cx.background_executor().timer(total - settle).await;
        if demo {
            let _ = app.update(cx, |app: &mut App, cx| app.dev_show("demo", cx));
        }
        if let Some(picture) = std::env::var("RECWIND_PICTURE").ok().and_then(|p| image::open(p).ok()) {
            let _ = app.update(cx, |app: &mut App, cx| app.dev_picture(&picture.into_rgb8(), cx));
        }
        if let Some(name) = dialog {
            let _ = app.update(cx, |app: &mut App, cx| app.dev_show(&name, cx));
        }
        cx.background_executor().timer(settle).await;
        let _ = cx.update(|window, cx| {
            match window.render_to_image().map(|image| image.save(&path)) {
                Ok(Ok(())) => {}
                other => eprintln!("cannot save the screenshot: {other:?}"),
            }
            cx.quit();
        });
    })
    .detach();
}
