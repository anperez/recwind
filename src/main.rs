// No console window behind the app on Windows (release builds only, so `cargo run` still prints).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod audio;
mod capture;
mod capture_view;
mod detector;
mod devices;
#[cfg(feature = "screenshot")]
mod devtools;
mod editlist;
mod editor_view;
mod events;
mod export;
mod ffmpeg;
mod i18n;
mod i18n_es;
mod icons;
mod meta;
mod player;
mod quality;
mod recorder;
mod session;
mod settings;
#[cfg(test)]
mod testutil;
mod text_input;
mod timeline;
mod ui;

use gpui::{px, size, AppContext, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions};
use std::path::PathBuf;
use text_input::secondary;

fn main() {
    // `recwind file.mp4` opens the editor on that file straight away
    let open: Option<PathBuf> = std::env::args().skip(1).find(|a| !a.starts_with('-')).map(PathBuf::from);
    gpui_platform::application().run(move |cx| {
        text_input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new(secondary!("q"), app::Quit, None),
            KeyBinding::new(secondary!("w"), app::Quit, None),
            KeyBinding::new(secondary!(","), app::OpenSettings, None),
        ]);
        // one window: closing it ends the application, also on macOS
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(960.), px(720.)), cx))),
            window_min_size: Some(size(px(640.), px(480.))),
            titlebar: Some(TitlebarOptions { title: Some("Recwind".into()), ..Default::default() }),
            app_id: Some("app.recwind.Recwind".into()),
            icon: window_icon(),
            ..Default::default()
        };
        let window = cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                #[cfg(feature = "screenshot")]
                devtools::start(window, cx);
                app::App::new(open, window, cx)
            })
        });
        cx.spawn(async move |cx| {
            if let Err(e) = window.await {
                eprintln!("recwind: cannot open the window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// The icon of the window. Only X11 asks for it: the other systems take it from the package.
fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let png = include_bytes!("../packaging/icon/recwind-256.png");
    image::load_from_memory(png).ok().map(|i| std::sync::Arc::new(i.into_rgba8()))
}
