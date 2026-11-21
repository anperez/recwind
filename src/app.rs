//! The application: menu, Capture / Editor tabs, settings dialog and window lifecycle.

use crate::audio::AudioOut;
use crate::capture_view::{self, Action, CaptureView};
use crate::devices::{self, Device};
use crate::dialogs::{self, Pick};
use crate::editor_view::EditorView;
use crate::i18n::{self, tr};
use crate::icons::icon_button;
use crate::settings::{self, Settings};
use crate::ui;
use eframe::egui::{self, Context, Key, Modifiers, RichText, Ui};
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
        ui::apply_style(ctx);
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
                self.status.clear();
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
        let answer = ui::dialog(ctx, "settings", tr("Capture settings"), 480.0, |ui| {
            ui::note(ui, tr("Choose your capture card. You only need to do this once."));
            ui.add_space(4.0);

            ui::section(ui, tr("Video input"));
            ui.horizontal(|ui| {
                let width = ui.available_width() - 44.0;
                device_combo(ui, "video", &d.video, &mut d.value.video, width);
                if icon_button(ui, "refresh", 18.0, None, true, tr("Refresh the device list")).clicked() {
                    d.video = devices::video_devices();
                    d.audio = devices::audio_devices();
                }
            });
            if d.video.is_empty() {
                ui::note(ui, tr("No capture device found. Connect the card and press the refresh button."));
            }

            ui::section(ui, tr("Audio input"));
            let width = ui.available_width();
            device_combo(ui, "audio", &d.audio, &mut d.value.audio, width);

            ui::section(ui, tr("Tape standard"));
            ui.horizontal(|ui| {
                for s in ["PAL", "NTSC"] {
                    let on = d.value.standard == s;
                    let text =
                        RichText::new(s).size(14.5).color(if on { egui::Color32::WHITE } else { ui.visuals().text_color() });
                    let b = egui::Button::new(text)
                        .fill(if on { ui::ACCENT } else { ui.visuals().widgets.inactive.weak_bg_fill })
                        .min_size(egui::vec2(84.0, 30.0));
                    if ui.add(b).clicked() {
                        d.value.standard = s.to_string();
                    }
                }
            });
            ui::note(ui, tr("PAL: Europe and most of the world. NTSC: North America and Japan."));

            ui::section(ui, tr("Language"));
            // language names are written in their own language, so they can always be found
            let shown = match d.value.language.as_str() {
                "en" => "English".to_string(),
                "es" => "Español".to_string(),
                _ => tr("System default").to_string(),
            };
            egui::ComboBox::from_id_salt("language").width(220.0).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut d.value.language, "auto".to_string(), tr("System default"));
                ui.selectable_value(&mut d.value.language, "en".to_string(), "English");
                ui.selectable_value(&mut d.value.language, "es".to_string(), "Español");
            });

            ui::button_row(ui, tr("Cancel"), tr("Save"), true)
        });
        if let Some(save) = answer {
            let value = d.value.clone();
            self.dialog = None;
            if save {
                self.apply_settings(value);
            }
        }
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tr("&File").replace('&', ""), |ui| {
                if ui.button(format!("{}    Ctrl+O", tr("Open for editing…"))).clicked() {
                    self.choose_file(&ctx);
                    ui.close();
                }
                if ui.button(format!("{}    Ctrl+,", tr("Capture settings…"))).clicked() {
                    self.open_settings();
                    ui.close();
                }
            });
            ui.separator();
            if ui::tab(ui, "camera", tr("Capture"), self.tab == Tab::Capture, true, "").clicked() {
                self.tab = Tab::Capture;
            }
            let has_editor = self.editor.is_some();
            let tip = if has_editor { "" } else { tr("Open a video to edit it (Ctrl+O)") };
            if ui::tab(ui, "film", tr("Editor"), self.tab == Tab::Editor, has_editor, tip).clicked() {
                self.tab = Tab::Editor;
            }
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

fn device_combo(ui: &mut Ui, id: &str, list: &[Device], value: &mut String, width: f32) {
    let selected = match list.iter().find(|d| d.value == *value) {
        Some(d) => d.label.clone(),
        None if value.is_empty() => tr("Choose…").to_string(),
        None => format!("{} ({value})", tr("not connected")),
    };
    egui::ComboBox::from_id_salt(id).width(width).selected_text(selected).show_ui(ui, |ui| {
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
            ui.label(RichText::new(if self.status.is_empty() { status } else { self.status.clone() }).size(13.0));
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
                "close" => self.dialog = None,
                "progress" => {
                    if let Some(e) = self.editor.as_mut() {
                        e.demo_progress();
                    }
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};
    use egui_kittest::Harness;

    fn harness() -> Harness<'static, Option<App>> {
        let mut h = Harness::builder().with_step_dt(0.02).with_size(egui::vec2(900.0, 600.0)).build_ui_state(
            |ui, app: &mut Option<App>| {
                let a = app.get_or_insert_with(|| {
                    let mut a = App::new(ui.ctx(), None);
                    // never touch the real settings file in a test
                    a.settings = Settings::default();
                    a
                });
                egui::Panel::top("menu").show_inside(ui, |ui| a.menu_bar(ui));
                a.settings_ui(ui.ctx());
            },
            None,
        );
        h.run_steps(3);
        h
    }

    fn app<'a>(h: &'a mut Harness<'static, Option<App>>) -> &'a mut App {
        h.state_mut().as_mut().unwrap()
    }

    #[test]
    fn the_editor_tab_is_disabled_until_a_video_is_open() {
        let mut h = harness();
        let editor = h.get_by_role_and_label(egui::accesskit::Role::Button, "Editor");
        assert!(editor.accesskit_node().is_disabled(), "no video yet: the Editor tab should be disabled");
        let capture = h.get_by_role_and_label(egui::accesskit::Role::Button, "Capture");
        assert!(!capture.accesskit_node().is_disabled());
        assert!(app(&mut h).tab == Tab::Capture);
    }

    #[test]
    fn settings_close_with_cancel_or_escape_without_saving() {
        let mut h = harness();
        app(&mut h).settings.standard = "PAL".into();
        app(&mut h).dialog = Some(SettingsDialog {
            video: vec![],
            audio: vec![],
            value: Settings { standard: "NTSC".into(), ..Settings::default() },
        });
        h.run_steps(3);
        assert!(h.query_by_label("Capture settings").is_some(), "the dialog should be showing");
        assert!(
            h.query_by_label("No capture device found. Connect the card and press the refresh button.").is_some(),
            "it should explain that no device was found"
        );
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
        h.run_steps(3);
        assert!(app(&mut h).dialog.is_none());
        assert_eq!(app(&mut h).settings.standard, "PAL", "Cancel must not change the settings");

        app(&mut h).dialog = Some(SettingsDialog { video: vec![], audio: vec![], value: Settings::default() });
        h.run_steps(3);
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(app(&mut h).dialog.is_none(), "Esc closes the dialog");
    }

    #[test]
    fn a_missing_device_is_shown_as_not_connected_not_as_a_raw_path() {
        let mut h = harness();
        let value = "/dev/video9".to_string();
        app(&mut h).dialog =
            Some(SettingsDialog { video: vec![], audio: vec![], value: Settings { video: value, ..Settings::default() } });
        h.run_steps(3);
        // a combo box exposes its current text as its value
        let values: Vec<String> = h
            .query_all_by_role(egui::accesskit::Role::ComboBox)
            .filter_map(|n| n.accesskit_node().value().map(|v| v.to_string()))
            .collect();
        assert!(values.iter().any(|v| v == "not connected (/dev/video9)"), "combo boxes show: {values:?}");
    }
}
