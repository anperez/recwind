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
mod dialogs;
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
mod timeline;
mod ui;

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result {
    // `recwind file.mp4` opens the editor on that file straight away
    let open: Option<PathBuf> = std::env::args().skip(1).find(|a| !a.starts_with('-')).map(PathBuf::from);
    // macOS shows the window icon in the Dock as it is, so it needs the margin that macOS icons have
    #[cfg(target_os = "macos")]
    let icon = include_bytes!("../packaging/icon/recwind-macos.png").as_slice();
    #[cfg(not(target_os = "macos"))]
    let icon = include_bytes!("../packaging/icon/recwind-256.png").as_slice();
    let icon = eframe::icon_data::from_png_bytes(icon).expect("the built-in icon is a valid PNG");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Recwind")
            .with_app_id("app.recwind.Recwind")
            .with_icon(icon)
            .with_inner_size([960.0, 720.0])
            .with_min_inner_size([640.0, 480.0]),
        #[cfg(windows)]
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native("Recwind", options, Box::new(move |cc| Ok(Box::new(app::App::new(&cc.egui_ctx, open.clone())))))
}
