//! The application: menu, Capture / Editor tabs, settings dialog and window lifecycle.

use crate::audio::AudioOut;
use crate::capture_view::{self, Action, CaptureView};
use crate::devices::{self, Device};
use crate::dialogs::{self, Pick};
use crate::editor_view::EditorView;
use crate::i18n::{self, tr};
use crate::icons::icon_toggle;
use crate::settings::{self, Settings};
use eframe::egui::{self, Context, Key, Modifiers, Ui};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Capture,
    Editor,
}

struct SettingsDialog {
    video: Vec<Device>,
    audio: Vec<Device>,
    value: Settings,
}

impl SettingsDialog {
    fn new(current: &Settings) -> Self {
        SettingsDialog { video: devices::video_devices(), audio: devices::audio_devices(), value: current.clone() }
    }
}

pub struct App {
    settings: Settings,
    audio: Option<AudioOut>,
    capture: CaptureView,
    editor: Option<EditorView>,
    tab: Tab,
    dialog: Option<SettingsDialog>,
    pick: Option<Pick>,
    status: String,
    first_frame: bool,
    #[cfg(feature = "screenshot")]
    dev: crate::devtools::Dev,
}

impl App {
    pub fn new(ctx: &Context, open: Option<PathBuf>) -> Self {
        egui_extras::install_image_loaders(ctx);
        let settings = settings::load();
        i18n::set(i18n::resolve(&settings.language));
        let (audio, audio_err) = match AudioOut::new() {
            Ok(a) => (Some(a), None),
            Err(e) => (None, Some(e)),
        };
        let capture = CaptureView::new(ctx, audio.as_ref());
        let mut app = App {
            settings,
            audio,
            capture,
            editor: None,
            tab: Tab::Capture,
            dialog: None,
            pick: None,
            status: audio_err.map(|e| format!("Audio: {e}")).unwrap_or_default(),
            first_frame: true,
            #[cfg(feature = "screenshot")]
            dev: crate::devtools::Dev::from_env(),
        };
        if let Some(p) = open {
            app.open_editor(ctx, p);
        }
        app
    }

    fn cfg_complete(&self) -> bool {
        !self.settings.video.is_empty() && !self.settings.audio.is_empty()
    }

    pub fn open_editor(&mut self, ctx: &Context, path: PathBuf) {
        match EditorView::open(path, ctx, self.audio.as_ref()) {
            Ok(e) => {
                self.editor = Some(e);
                self.tab = Tab::Editor;
            }
            Err(e) => self.status = e,
        }
    }

    fn open_settings(&mut self) {
        if self.capture.state == capture_view::RecState::Idle {
            self.dialog = Some(SettingsDialog::new(&self.settings));
        }
    }

    fn apply_settings(&mut self, s: Settings) {
        let lang_changed = s.language != self.settings.language;
        self.settings = s;
        let _ = settings::save(&self.settings);
        if lang_changed {
            i18n::set(i18n::resolve(&self.settings.language));
        }
        self.capture.restart_preview(&self.settings);
    }

    fn settings_ui(&mut self, ctx: &Context) {
        let Some(d) = self.dialog.as_mut() else { return };
        let mut result: Option<bool> = None;
        egui::Modal::new(egui::Id::new("settings")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(tr("Capture settings"));
            ui.add_space(6.0);
            egui::Grid::new("settings-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label(tr("Video input:"));
                device_combo(ui, "video", &d.video, &mut d.value.video);
                ui.end_row();
                ui.label(tr("Audio input:"));
                device_combo(ui, "audio", &d.audio, &mut d.value.audio);
                ui.end_row();
                ui.label(tr("Tape standard:"));
                egui::ComboBox::from_id_salt("standard").selected_text(d.value.standard.clone()).show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.value.standard, "PAL".to_string(), "PAL");
                    ui.selectable_value(&mut d.value.standard, "NTSC".to_string(), "NTSC");
                });
                ui.end_row();
                ui.label(tr("Language:"));
                // language names are written in their own language, so they can always be found
                let shown = match d.value.language.as_str() {
                    "en" => "English".to_string(),
                    "es" => "Español".to_string(),
                    _ => tr("System default").to_string(),
                };
                egui::ComboBox::from_id_salt("language").selected_text(shown).show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.value.language, "auto".to_string(), tr("System default"));
                    ui.selectable_value(&mut d.value.language, "en".to_string(), "English");
                    ui.selectable_value(&mut d.value.language, "es".to_string(), "Español");
                });
                ui.end_row();
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(tr("OK")).clicked() {
                    result = Some(true);
                }
                if ui.button(tr("Cancel")).clicked() {
                    result = Some(false);
                }
            });
        });
        if let Some(ok) = result {
            let value = d.value.clone();
            self.dialog = None;
            if ok {
                self.apply_settings(value);
            }
        }
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tr("&File").replace('&', ""), |ui| {
                if ui.button(format!("{}  Ctrl+O", tr("Open for editing…"))).clicked() {
                    self.choose_file(&ctx);
                    ui.close();
                }
                if ui.button(format!("{}  Ctrl+,", tr("Capture settings…"))).clicked() {
                    self.open_settings();
                    ui.close();
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_toggle(ui, "film", 20.0, self.tab == Tab::Editor, tr("Editor")).clicked() && self.editor.is_some() {
                    self.tab = Tab::Editor;
                }
                if icon_toggle(ui, "camera", 20.0, self.tab == Tab::Capture, tr("Capture")).clicked() {
                    self.tab = Tab::Capture;
                }
            });
        });
    }

    fn choose_file(&mut self, ctx: &Context) {
        if self.pick.is_none() {
            let dir = self
                .capture
                .last_file
                .as_ref()
                .and_then(|p| p.parent())
                .map(|p| p.to_path_buf())
                .or_else(|| Some(capture_view::temp_dir()));
            self.pick = Some(dialogs::pick_file(dir, ("Video", &["mp4", "mkv", "mov", "avi"]), capture_view::repaint_fn(ctx)));
        }
    }
}

fn device_combo(ui: &mut Ui, id: &str, list: &[Device], value: &mut String) {
    let selected = list.iter().find(|d| d.value == *value).map(|d| d.label.clone()).unwrap_or_else(|| {
        if value.is_empty() {
            String::new()
        } else {
            value.clone()
        }
    });
    egui::ComboBox::from_id_salt(id).width(300.0).selected_text(selected).show_ui(ui, |ui| {
        for d in list {
            ui.selectable_value(value, d.value.clone(), &d.label);
        }
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        if self.first_frame {
            self.first_frame = false;
            if self.cfg_complete() {
                self.capture.restart_preview(&self.settings);
            } else {
                self.open_settings();
            }
        }

        // keyboard shortcuts of the app itself
        if self.dialog.is_none() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
                self.choose_file(&ctx);
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Comma)) {
                self.open_settings();
            }
        }

        // closing the window while recording or exporting must ask first
        if ctx.input(|i| i.viewport().close_requested()) {
            let exporting = self.editor.as_ref().map(|e| e.is_busy()).unwrap_or(false);
            if exporting {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.status = tr("Wait for the export to finish or cancel it").to_string();
            } else if !self.capture.can_close() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else {
                self.capture.shutdown();
                if let Some(e) = self.editor.as_mut() {
                    e.shutdown();
                }
            }
        }

        // a file chosen with File > Open
        if let Some(rx) = &self.pick {
            if let Ok(res) = rx.try_recv() {
                self.pick = None;
                if let Some(p) = res {
                    self.open_editor(&ctx, p);
                }
            }
        }

        // capture keeps running (preview, recording) whichever tab is showing
        let action = self.capture.tick(&ctx, &self.settings, self.audio.as_ref());
        match action {
            Some(Action::OpenSettings) => self.open_settings(),
            Some(Action::OpenEditor(p)) => self.open_editor(&ctx, p),
            None => {}
        }

        egui::Panel::top("menu").show_inside(ui, |ui| self.menu_bar(ui));

        let status = match (self.tab, &self.editor) {
            (Tab::Editor, Some(e)) => e.status.clone(),
            _ => self.capture.status.clone(),
        };
        egui::Panel::bottom("status").show_inside(ui, |ui| {
            ui.label(if self.status.is_empty() { status } else { self.status.clone() });
        });

        let mut action = None;
        match (self.tab, self.editor.as_mut()) {
            (Tab::Editor, Some(e)) => e.show(ui),
            _ => action = self.capture.show(ui, &self.settings),
        }
        match action {
            Some(Action::OpenSettings) => self.open_settings(),
            Some(Action::OpenEditor(p)) => self.open_editor(&ctx, p),
            None => {}
        }

        self.settings_ui(&ctx);
        #[cfg(feature = "screenshot")]
        self.dev_step(&ctx);
    }
}

#[cfg(feature = "screenshot")]
impl App {
    fn dev_step(&mut self, ctx: &Context) {
        use crate::devtools::Step;
        match self.dev.step(ctx) {
            Some(Step::Demo) => {
                if let Some(e) = self.editor.as_mut() {
                    e.demo_setup();
                }
            }
            Some(Step::Dialog(name)) => match name.as_str() {
                "settings" => self.open_settings(),
                "export" => {
                    if let Some(e) = self.editor.as_mut() {
                        e.open_export();
                    }
                }
                _ => {}
            },
            None => {}
        }
    }
}
